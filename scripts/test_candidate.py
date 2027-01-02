"""Use synthetic Actions responses and real release validation, offline."""

from contextlib import redirect_stdout
from datetime import datetime, timedelta, timezone
import io
from pathlib import Path
import re
import shutil
import unittest
from unittest.mock import patch
import zipfile

import candidate as c
from test_release import CandidateFixture


SHA = "a" * 40
RUN = "/actions/runs/17"
PUBLISH_JOBS = {"汇总校验并发布", "校验并发布 Windows 未签名预览版"}


def workflow_job_names():
    workflow = (Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    for name in re.findall(r"^    name: (.+)$", workflow.split("\njobs:\n", 1)[1], re.MULTILINE):
        if "${{ matrix.arch }}" in name:
            for arch in ("x86_64", "aarch64"):
                yield name.replace("${{ matrix.arch }}", arch)
        else:
            yield name


class ReuseTests(CandidateFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        self.out = self.root / "verified"
        repo = dict(id=c.REPO_ID, full_name=c.REPO)
        self.run = dict(id=17, head_sha=SHA, head_branch="main", repository=repo, head_repository=repo,
                        status="completed", conclusion="success", run_attempt=1, event="workflow_dispatch",
                        path=".github/workflows/ci.yml", created_at=datetime.now(timezone.utc).isoformat())
        self.jobs = {name: dict(name=name, run_id=17, run_attempt=1, head_sha=SHA, status="completed",
                                conclusion="skipped" if name in PUBLISH_JOBS else "success", steps=[])
                     for name in workflow_job_names()}
        for job, steps in [
            (c.WINDOWS, ["代码签名（配置了证书时）", "重建归档并核对最终产物"]),
            (c.MACOS, ["代码签名（配置了证书时）", "压缩、公证与装订（配置了公证凭据时）", "打包产物与状态说明"]),
        ]:
            self.jobs[job]["steps"] = [dict(name=name, conclusion="success") for name in steps]
        self.items = []
        self.responses = {
            "/git/ref/heads/main": {"object": {"sha": SHA}}, RUN: self.run,
            RUN + "/attempts/1/jobs": dict(total_count=len(self.jobs), jobs=list(self.jobs.values())),
            RUN + "/artifacts": dict(total_count=4, artifacts=self.items),
        }
        self.enterContext(patch.object(c, "api", side_effect=self.responses.__getitem__))
        self.enterContext(patch.object(c, "download", side_effect=self.download))
        self.enterContext(redirect_stdout(io.StringIO()))

    def archives(self, *, notice="应用包已通过 Apple 公证与装订", extra=None):
        self.fixture(windows_notice="本产物已做代码签名并带时间戳".encode(), mac_notice=notice.encode())
        for index, folder in enumerate(sorted(self.root.glob("xun-desktop-*")), 1):
            path = self.root / f"{index}.zip"
            with zipfile.ZipFile(path, "w") as z:
                for file in folder.iterdir():
                    z.write(file, file.name)
                if extra and folder.name.endswith("windows"):
                    z.writestr(extra, b"bad")
            self.items.append(dict(id=index, name=folder.name, expired=False,
                                   size_in_bytes=path.stat().st_size, digest="sha256:" + c.release.digest(path),
                                   workflow_run=dict(id=17, head_sha=SHA, head_branch="main",
                                                     repository_id=c.REPO_ID, head_repository_id=c.REPO_ID)))

    def download(self, index, dest):
        shutil.copyfile(self.root / f"{index}.zip", dest)

    def fetch(self):
        c.fetch(17, SHA, "1.2.3", self.out)

    def test_complete_transfer_rechecks_main_and_assets_without_publishing(self):
        self.assertCountEqual(workflow_job_names(), c.JOBS)
        self.archives()
        self.fetch()
        self.assertEqual(c.download.call_count, 4)
        self.assertEqual([call.args[0] for call in c.api.call_args_list],
                         [RUN, "/git/ref/heads/main", RUN + "/attempts/1/jobs", RUN + "/artifacts"] * 2)
        _, checksums = c.release.verify_candidate(self.out, "1.2.3")
        self.assertEqual(len(checksums), 8)
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.fetch()

    def test_both_publish_jobs_must_be_present_and_skipped(self):
        response = self.responses[RUN + "/attempts/1/jobs"]
        for name in PUBLISH_JOBS:
            with self.subTest(name=name, conclusion="success"), patch.dict(self.jobs[name], conclusion="success"):
                with self.assertRaisesRegex(ValueError, "unexpected job"):
                    self.fetch()
            remaining = [job for job in response["jobs"] if job["name"] != name]
            with self.subTest(name=name, missing=True), patch.dict(response, total_count=len(remaining), jobs=remaining):
                with self.assertRaisesRegex(ValueError, "incomplete"):
                    self.fetch()
        c.download.assert_not_called()

    def test_dirty_checkout_does_not_supply_a_candidate_sha(self):
        with patch.object(c.subprocess, "check_output", return_value=b" M nsh.json\n"):
            with self.assertRaisesRegex(ValueError, "clean checkout"):
                c.checkout_sha()
        c.api.assert_not_called()

    def test_wrong_source_age_attempt_and_missing_jobs_stop_before_download(self):
        old = datetime.now(timezone.utc) - timedelta(days=1)
        for change in (dict(run_attempt=2), dict(event="pull_request"), dict(head_branch="topic"),
                       dict(head_sha="other"), dict(created_at=old.isoformat()), dict(conclusion="failure"),
                       dict(path="preview.yml"), dict(head_repository=dict(id=42, full_name=c.REPO))):
            with self.subTest(change=change), patch.dict(self.run, change), self.assertRaises(ValueError):
                self.fetch()
        for job in self.jobs.values():
            with patch.dict(job, conclusion="failure"), self.assertRaisesRegex(ValueError, "unexpected job"):
                self.fetch()
            for step in job["steps"]:
                with patch.dict(step, conclusion="skipped"), self.assertRaisesRegex(ValueError, "signing"):
                    self.fetch()
        self.responses[RUN + "/attempts/1/jobs"]["jobs"].pop()
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.fetch()
        c.download.assert_not_called()

    def test_reject_fast_expired_or_mixed_run_artifacts(self):
        self.archives()
        item = self.items[0]
        for change in (dict(name="fast-" + item["name"]), dict(expired=True), dict(digest=""),
                       dict(id=self.items[1]["id"]), dict(workflow_run=dict(item["workflow_run"], id=18))):
            with patch.dict(item, change), self.assertRaises(ValueError):
                self.fetch()
        c.download.assert_not_called()

    def test_bad_digest_or_mid_download_change_leaves_no_candidate(self):
        self.archives()
        with patch.dict(self.items[0], digest="sha256:" + "0" * 64), self.assertRaisesRegex(ValueError, "digest"):
            self.fetch()
        for target, change, message in [(self.responses["/git/ref/heads/main"]["object"], dict(sha="other"), "current main"),
                                        (self.items[0], dict(id=20), "inventory changed")]:
            def download(index, dest):
                self.download(index, dest)
                target.update(change)

            with patch.dict(target), patch.object(c, "download", download), self.assertRaisesRegex(ValueError, message):
                self.fetch()
            self.assertFalse(self.out.exists())

    def test_notice_must_agree_with_notarization_step(self):
        self.archives(notice="本次构建未公证")
        with self.assertRaisesRegex(ValueError, "signed status"):
            self.fetch()
        self.assertFalse(self.out.exists())

    def test_invalid_archive_name_rejected_before_extraction(self):
        self.archives(extra="../outside")
        with self.assertRaisesRegex(ValueError, "archive entry"):
            self.fetch()
        self.assertFalse(self.out.exists())

    def test_capacity_requires_both_annotations_and_no_executed_steps(self):
        self.run["conclusion"] = "failure"
        mac = self.jobs[c.MACOS]
        mac.update(id=88, conclusion="cancelled", labels=["macos-latest"], runner_id=0, steps=[])
        annotations = [dict(message="not acquired by Runner of type hosted")]
        self.responses["/check-runs/88/annotations"] = annotations
        with self.assertRaisesRegex(ValueError, "capacity"):
            c.inspect_run(17, SHA, capacity=True)
        annotations.append(dict(message="capacity constraints for macOS arm64"))
        self.assertEqual(c.inspect_run(17, SHA, capacity=True), 88)
        mac["steps"].append(dict(name="checkout"))
        with self.assertRaisesRegex(ValueError, "runner started"):
            c.inspect_run(17, SHA, capacity=True)
        c.download.assert_not_called()
