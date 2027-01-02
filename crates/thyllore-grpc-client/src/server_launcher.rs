use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const TRAINING_REPO_ENV: &str = "ANIMATION_TRAINING_PATH";
const TRAINING_REPO_FALLBACK: &str = "../AnimationModelTraining";
const SERVER_CONFIG_PATH: &str = "configs/env/server.yaml";
const SERVER_PORT: u16 = 50051;
const PORT_PROBE_TIMEOUT: Duration = Duration::from_millis(200);
const STOP_GRACE_PERIOD: Duration = Duration::from_secs(3);
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

pub struct TrainingServerProcess {
    child: Child,
}

impl TrainingServerProcess {
    pub fn launch(stdout: Stdio, stderr: Stdio) -> Result<Self, String> {
        if is_training_server_listening() {
            return Err(format!(
                "Port {} already has a server listening",
                SERVER_PORT
            ));
        }

        let repo_dir = training_repo_dir();
        write_mesh_debug_setting(&repo_dir.join(SERVER_CONFIG_PATH), cfg!(debug_assertions))?;

        let mut command = Command::new("uv");
        command
            .args(["run", "python", "-m", "anim_ml.server.service"])
            .args(["--config", SERVER_CONFIG_PATH])
            .current_dir(&repo_dir)
            .stdout(stdout)
            .stderr(stderr);
        isolate_process_group(&mut command);

        let child = command.spawn().map_err(|e| {
            format!(
                "Failed to start the server with uv in {}: {}",
                repo_dir.display(),
                e
            )
        })?;

        Ok(Self { child })
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn poll_exit_status(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// Stops the server on a thread of its own, so the caller does not wait out the grace period; the
    /// thread ends once every launched process exited.
    pub fn stop_in_background(self) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || drop(self))
    }
}

impl Drop for TrainingServerProcess {
    fn drop(&mut self) {
        stop_process_tree(&mut self.child, STOP_GRACE_PERIOD);
    }
}

/// Asks the launched processes to exit and kills the ones still running once `grace_period` is over, so
/// the caller never waits longer than that for a server that does not answer.
fn stop_process_tree(child: &mut Child, grace_period: Duration) {
    request_process_tree_exit(child);
    if !has_process_tree_exited_within(child, grace_period) {
        kill_process_tree(child);
    }
    let _ = child.wait();
}

fn has_process_tree_exited_within(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;

    loop {
        if !is_process_tree_running(child) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(EXIT_POLL_INTERVAL);
    }
}

pub fn is_training_server_listening() -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, SERVER_PORT));
    TcpStream::connect_timeout(&address, PORT_PROBE_TIMEOUT).is_ok()
}

fn training_repo_dir() -> PathBuf {
    std::env::var_os(TRAINING_REPO_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(TRAINING_REPO_FALLBACK))
}

#[cfg(unix)]
fn isolate_process_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    command.process_group(0);
}

#[cfg(not(unix))]
fn isolate_process_group(_command: &mut Command) {}

#[cfg(unix)]
fn request_process_tree_exit(child: &mut Child) {
    if !signal_process_group(child, "-TERM") {
        let _ = child.kill();
    }
}

#[cfg(unix)]
fn kill_process_tree(child: &mut Child) {
    if !signal_process_group(child, "-KILL") {
        let _ = child.kill();
    }
}

// A worker can outlive uv, and an exited uv that is not reaped would keep its group alive as a zombie.
#[cfg(unix)]
fn is_process_tree_running(child: &mut Child) -> bool {
    let is_launcher_running = matches!(child.try_wait(), Ok(None));

    is_launcher_running || signal_process_group(child, "-0")
}

// uv and the model workers are separate processes, so the signal goes to the whole group.
#[cfg(unix)]
fn signal_process_group(child: &Child, signal: &str) -> bool {
    let group = format!("-{}", child.id());
    let signalled = Command::new("kill")
        .args([signal, "--", &group])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    matches!(signalled, Ok(status) if status.success())
}

// Windows has no signal a console-less process tree answers, so the request is already the kill.
#[cfg(not(unix))]
fn request_process_tree_exit(child: &mut Child) {
    kill_process_tree(child);
}

// taskkill /T has already ended the descendants, so the launcher is the one process left to wait for.
#[cfg(not(unix))]
fn is_process_tree_running(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

// uv and the model workers are separate processes: taskkill /T ends the launcher with its descendants.
#[cfg(not(unix))]
fn kill_process_tree(child: &mut Child) {
    let process_id = child.id().to_string();
    let killed = Command::new("taskkill")
        .args(["/PID", &process_id, "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    if !matches!(killed, Ok(status) if status.success()) {
        let _ = child.kill();
    }
}

fn write_mesh_debug_setting(config_path: &Path, debug: bool) -> Result<(), String> {
    let content = std::fs::read_to_string(config_path)
        .map_err(|e| format!("Failed to read {}: {}", config_path.display(), e))?;

    let updated = set_yaml_debug_field(&content, debug);
    if updated == content {
        return Ok(());
    }

    std::fs::write(config_path, &updated)
        .map_err(|e| format!("Failed to write {}: {}", config_path.display(), e))
}

fn set_yaml_debug_field(content: &str, debug: bool) -> String {
    let debug_value = if debug { "true" } else { "false" };
    let mut lines: Vec<String> = content.lines().map(String::from).collect();
    let mut found = false;

    for line in &mut lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with("debug:") {
            let indent = &line[..line.len() - trimmed.len()];
            *line = format!("{}debug: {}", indent, debug_value);
            found = true;
            break;
        }
    }

    if !found {
        let mesh_idx = lines
            .iter()
            .position(|l| l.trim_start().starts_with("mesh:"));
        if let Some(idx) = mesh_idx {
            let indent = find_mesh_section_indent(&lines, idx);
            lines.insert(idx + 1, format!("{}debug: {}", indent, debug_value));
        }
    }

    let mut result = lines.join("\n");
    if content.ends_with('\n') && !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

fn find_mesh_section_indent(lines: &[String], mesh_idx: usize) -> String {
    for line in &lines[mesh_idx + 1..] {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        if !trimmed.starts_with('#') {
            let indent_len = line.len() - trimmed.len();
            return line[..indent_len].to_string();
        }
    }
    "  ".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_set_debug_true_when_exists() {
        let input = "mesh:\n  model_name: trellis\n  debug: false\n";
        let result = set_yaml_debug_field(input, true);
        assert_eq!(result, "mesh:\n  model_name: trellis\n  debug: true\n");
    }

    #[test]
    fn test_set_debug_false_when_exists() {
        let input = "mesh:\n  debug: true\n  device: cuda\n";
        let result = set_yaml_debug_field(input, false);
        assert_eq!(result, "mesh:\n  debug: false\n  device: cuda\n");
    }

    #[test]
    fn test_insert_debug_when_missing() {
        let input = "mesh:\n  model_name: trellis\n  device: cuda\n";
        let result = set_yaml_debug_field(input, true);
        assert_eq!(
            result,
            "mesh:\n  debug: true\n  model_name: trellis\n  device: cuda\n"
        );
    }

    #[cfg(unix)]
    fn spawn_in_own_group(script: &str) -> Child {
        let mut command = Command::new("sh");
        command
            .args(["-c", script])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        isolate_process_group(&mut command);

        command.spawn().expect("sh starts")
    }

    #[cfg(unix)]
    fn wait_for_ready_line(child: &mut Child) {
        use std::io::{BufRead, BufReader};

        let stdout = child.stdout.take().expect("piped stdout");
        let mut ready_line = String::new();
        BufReader::new(stdout)
            .read_line(&mut ready_line)
            .expect("the script reports that it runs");
    }

    // A killed grandchild stays in its group until the init process reaps it, which the kill does not wait for.
    #[cfg(unix)]
    fn has_process_group_left_within(group_leader: u32, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let is_group_alive = || {
            Command::new("kill")
                .args(["-0", "--", &format!("-{group_leader}")])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };

        while is_group_alive() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(EXIT_POLL_INTERVAL);
        }
        true
    }

    #[cfg(unix)]
    #[test]
    fn a_process_tree_that_ignores_the_exit_request_is_killed_when_the_grace_period_ends() {
        let mut child = spawn_in_own_group("trap '' TERM; sleep 60 & echo ready; wait");
        wait_for_ready_line(&mut child);
        let group_leader = child.id();
        let stop_started = Instant::now();

        stop_process_tree(&mut child, Duration::from_millis(200));

        assert!(stop_started.elapsed() < Duration::from_secs(10));
        assert!(matches!(child.try_wait(), Ok(Some(_))));
        assert!(has_process_group_left_within(
            group_leader,
            Duration::from_secs(5)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_worker_that_outlives_its_launcher_is_killed_when_the_grace_period_ends() {
        let mut child = spawn_in_own_group("(trap '' TERM; sleep 60) & echo ready; wait");
        wait_for_ready_line(&mut child);
        let group_leader = child.id();

        stop_process_tree(&mut child, Duration::from_millis(200));

        assert!(matches!(child.try_wait(), Ok(Some(_))));
        assert!(has_process_group_left_within(
            group_leader,
            Duration::from_secs(5)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_process_tree_that_answers_the_exit_request_is_not_waited_for_longer() {
        let mut child = spawn_in_own_group("sleep 60 & echo ready; wait");
        wait_for_ready_line(&mut child);
        let stop_started = Instant::now();

        stop_process_tree(&mut child, Duration::from_secs(30));

        assert!(stop_started.elapsed() < Duration::from_secs(10));
        assert!(matches!(child.try_wait(), Ok(Some(_))));
    }

    #[test]
    fn test_preserves_trailing_newline() {
        let input = "mesh:\n  debug: false\n";
        let result = set_yaml_debug_field(input, true);
        assert!(result.ends_with('\n'));
    }
}
