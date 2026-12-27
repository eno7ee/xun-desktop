"""N5 offline prototype: can a fresh process undo an interrupted takeover?"""

import unittest
from copy import deepcopy


class Scene:
    def __init__(self):
        self.current = {"resource": ("old", "idle"), "entry": ("old", "direct")}
        self.journal = {}
        self.writes = []
        self.proxy = "off"
        self.permitted = True

    def write(self, key, value):
        self.current[key] = value
        self.writes.append((key, value))

    def enable_proxy(self):
        if self.journal:
            return False
        self.proxy = "on"
        return True


def start(scene, session, *, authorized, ready, validated):
    if not (authorized and scene.permitted and ready and validated):
        raise PermissionError("missing prerequisite")
    if scene.proxy != "off" or scene.journal:
        raise PermissionError("conflicting access mode")

    targets = {"resource": (session, "prepared"), "entry": (session, "local")}
    scene.journal = {key: (scene.current[key], target) for key, target in targets.items()}
    yield "recorded"
    for key, target in targets.items():
        scene.write(key, target)
        yield key


def recover(scene, *, fail_at=None):
    released = []
    for key in reversed(scene.journal):
        before, target = scene.journal[key]
        live = scene.current[key]
        if live == before:
            continue
        if live != target:
            owner, _ = live
            if not owner or owner == target[0]:
                return "uncertain", released
            released.append(key)
            continue
        if not scene.permitted or key == fail_at:
            return "retry", released
        scene.write(key, before)
    scene.journal.clear()
    return "done", released


class RecoveryDrill(unittest.TestCase):
    def setUp(self):
        self.scene = Scene()
        self.before = self.scene.current.copy()
        self.inputs = dict(authorized=True, ready=True, validated=True)

    def interrupt_after(self, checkpoint):
        # Discard the suspended process. Only the scene survives.
        for step in start(self.scene, "session-A", **self.inputs):
            if step == checkpoint:
                return
        self.fail(f"checkpoint not reached: {checkpoint}")

    def assert_blocked(self):
        snapshot = deepcopy(vars(self.scene))
        with self.assertRaises(PermissionError):
            list(start(self.scene, "session-B", **self.inputs))
        self.assertEqual(vars(self.scene), snapshot)

    def test_each_missing_prerequisite_blocks_before_recording(self):
        for key in self.inputs:
            with self.subTest(key=key):
                self.inputs[key] = False
                self.assert_blocked()
                self.inputs[key] = True
        self.scene.permitted = False
        self.assert_blocked()

    def test_proxy_exclusion_in_both_directions(self):
        for mode in ("on", "pending", "unknown"):
            self.scene.proxy = mode
            self.assert_blocked()
        self.scene.proxy = "off"
        self.interrupt_after("resource")
        self.assert_blocked()
        self.assertFalse(self.scene.enable_proxy())
        self.assertEqual(recover(self.scene), ("done", []))
        self.assertTrue(self.scene.enable_proxy())

    def test_restart_at_every_write_boundary(self):
        prepare = ("resource", ("session-A", "prepared"))
        divert = ("entry", ("session-A", "local"))
        for checkpoint, applied in (
            ("recorded", []), ("resource", [prepare]), ("entry", [prepare, divert])
        ):
            with self.subTest(checkpoint=checkpoint):
                self.scene = Scene()
                self.interrupt_after(checkpoint)
                self.assertTrue(self.scene.journal)
                self.assertEqual(self.scene.writes, applied)
                self.assertEqual(recover(self.scene), ("done", []))
                self.assertFalse(self.scene.journal)
                self.assertEqual(recover(self.scene), ("done", []))
                undo = [(key, self.before[key]) for key, _ in reversed(applied)]
                self.assertEqual(self.scene.writes, applied + undo)
                self.assertEqual(self.scene.current, self.before)

    def test_clean_shutdown_restores_nondefault_values(self):
        self.scene.current["entry"] = ("previous", "custom")
        original = self.scene.current.copy()
        list(start(self.scene, "session-A", **self.inputs))
        self.assertEqual(recover(self.scene), ("done", []))
        self.assertEqual(self.scene.current, original)
        self.assertFalse(self.scene.journal)

    def test_external_owner_with_same_value_wins(self):
        self.interrupt_after("entry")
        external = ("session-B", "local")
        self.scene.current["entry"] = external
        self.assertEqual(recover(self.scene), ("done", ["entry"]))
        self.assertEqual(self.scene.current, {**self.before, "entry": external})
        self.assertEqual(self.scene.writes[2:], [("resource", self.before["resource"])])
        self.assertFalse(self.scene.journal)

    def test_uncertain_entry_preserves_resource_and_record(self):
        self.interrupt_after("entry")
        for entry in ((None, "local"), ("session-A", "changed")):
            self.scene.current["entry"] = entry
            self.assertEqual(recover(self.scene), ("uncertain", []))
            self.assertEqual(len(self.scene.writes), 2)
            self.assertTrue(self.scene.journal)

    def test_retry_after_permission_loss_and_partial_restore(self):
        self.interrupt_after("entry")
        scene = self.scene
        scene.permitted = False
        self.assertEqual(recover(scene), ("retry", []))
        scene.permitted = True
        self.assertEqual(recover(scene, fail_at="entry"), ("retry", []))
        self.assertEqual(len(scene.writes), 2)
        self.assertEqual(recover(scene, fail_at="resource"), ("retry", []))
        self.assertEqual(scene.writes[2:], [("entry", self.before["entry"])])
        self.assertTrue(scene.journal)
        self.assert_blocked()
        self.assertFalse(scene.enable_proxy())
        self.assertEqual(recover(scene), ("done", []))
        self.assertEqual(scene.writes[3:], [("resource", self.before["resource"])])
        self.assertEqual(scene.current, self.before)
        self.assertFalse(scene.journal)


if __name__ == "__main__":
    unittest.main()
