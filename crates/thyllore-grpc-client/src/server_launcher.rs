use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

const TRAINING_REPO_ENV: &str = "ANIMATION_TRAINING_PATH";
const TRAINING_REPO_FALLBACK: &str = "../AnimationModelTraining";
const SERVER_CONFIG_PATH: &str = "configs/env/server.yaml";
const SERVER_PORT: u16 = 50051;
const PORT_PROBE_TIMEOUT: Duration = Duration::from_millis(200);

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
}

impl Drop for TrainingServerProcess {
    fn drop(&mut self) {
        terminate_process_group(&mut self.child);
        let _ = self.child.wait();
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

// uv and the model workers are separate processes, so the signal goes to the whole group.
#[cfg(unix)]
fn terminate_process_group(child: &mut Child) {
    let group = format!("-{}", child.id());
    let signalled = Command::new("kill")
        .args(["-TERM", "--", &group])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    if !matches!(signalled, Ok(status) if status.success()) {
        let _ = child.kill();
    }
}

#[cfg(not(unix))]
fn terminate_process_group(child: &mut Child) {
    let _ = child.kill();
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

    #[test]
    fn test_preserves_trailing_newline() {
        let input = "mesh:\n  debug: false\n";
        let result = set_yaml_debug_field(input, true);
        assert!(result.ends_with('\n'));
    }
}
