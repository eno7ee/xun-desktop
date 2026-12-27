mod capture;
pub mod connectivity;
pub mod control_plane;
pub mod explain;
pub mod inspection;
#[cfg(target_os = "windows")]
pub(crate) mod job_windows;
pub mod kernel_process;
pub mod locator;
pub mod logs;
#[cfg(unix)]
pub mod orphan;
pub mod probe;
mod text;
pub mod update;
pub mod validate;

#[cfg(unix)]
pub use orphan::{ReclaimNotice, reclaim_stale_kernel};

pub use control_plane::{ControlPlane, ControlPlaneError, Readiness, StatEntry, SysStats};
pub use explain::{
    EXPLAIN_TIMEOUT, ExplainBalancer, ExplainCertainty, ExplainDecision, ExplainDnsPremise,
    ExplainInput, ExplainOutcome, ExplainPremises, ExplainReport, ExplainRequest, ExplainRule,
    ExplainSniffPremise, Network, explain_route, explain_route_with_timeout, parse_report,
};
pub use inspection::{
    CAPABILITIES_TIMEOUT, ChangeKind, ConfigChange, ConfigDiff, ConfigSchema, DIFF_TIMEOUT,
    DOCTOR_TIMEOUT, DiffImpact, DoctorCheck, DoctorReport, DoctorStatus, InspectionError,
    KernelCapabilities, RuntimeStatus, SCHEMA_TIMEOUT, STATUS_TIMEOUT, diff_config_files,
    diff_config_files_with_timeout, is_loopback_management_addr, parse_capabilities,
    parse_config_diff, parse_config_schema, parse_doctor, parse_runtime_status, probe_capabilities,
    probe_capabilities_with_timeout, probe_config_schema, probe_config_schema_with_timeout,
    query_status, query_status_with_timeout, run_doctor, run_doctor_with_timeout,
};
pub use kernel_process::{
    ExitInfo, ExitKind, KernelProcess, KernelState, PIDFILE_NAME, SpawnError, SpawnSpec, StopError,
    WaitReadyError,
};
pub use locator::{KERNEL_ENV_VAR, KernelLocateError, locate_from, locate_kernel};
pub use logs::{LogBatch, LogRing, LogSnapshot};
pub use probe::{Socks5ProbeOutcome, probe_socks5, probe_socks5_inbound};
pub use text::io_reason;
pub use update::{
    Arch, Decision, DecisionError, KERNEL_REPO, LatestRelease, Os, Platform, Sha256, TagError,
    Version, VersionError, checksum_name, parse_checksum, parse_tag,
};
pub use validate::{
    TempConfig, VALIDATE_TIMEOUT, ValidateIssue, ValidateOutcome, validate_config,
    validate_config_with_timeout,
};
