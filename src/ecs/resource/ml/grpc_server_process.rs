use std::fs::File;
use std::process::Stdio;

use thyllore_grpc_client::TrainingServerProcess;

const STDOUT_LOG_PATH: &str = "log/grpc_server_stdout.txt";
const STDERR_LOG_PATH: &str = "log/grpc_server_stderr.txt";

#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct GrpcServerProcess {
    process: Option<TrainingServerProcess>,
    pub last_error: Option<String>,
}

impl GrpcServerProcess {
    pub fn start(&mut self) -> Result<(), String> {
        if self.is_running() {
            return Err("Server is already running".to_string());
        }

        self.last_error = None;

        let stdout_file = File::create(STDOUT_LOG_PATH)
            .map_err(|e| format!("Failed to create stdout log: {}", e))?;
        let stderr_file = File::create(STDERR_LOG_PATH)
            .map_err(|e| format!("Failed to create stderr log: {}", e))?;

        let process =
            TrainingServerProcess::launch(Stdio::from(stdout_file), Stdio::from(stderr_file))?;

        log!("gRPC server started (pid={})", process.id());
        self.process = Some(process);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(process) = self.process.take() {
            let pid = process.id();
            drop(process);
            log!("gRPC server stopped (pid={})", pid);
        }
    }

    pub fn is_running(&mut self) -> bool {
        let Some(process) = self.process.as_mut() else {
            return false;
        };

        match process.poll_exit_status() {
            Ok(None) => true,
            Ok(Some(status)) => {
                if !status.success() {
                    let last_line = read_last_stderr_line();
                    log_error!("gRPC server exited with {}: {}", status, last_line);
                    self.last_error = Some(last_line);
                }
                self.process = None;
                false
            }
            Err(_) => {
                self.process = None;
                false
            }
        }
    }
}

fn read_last_stderr_line() -> String {
    std::fs::read_to_string(STDERR_LOG_PATH)
        .unwrap_or_default()
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("Unknown error")
        .to_string()
}

#[cfg(feature = "text-to-motion")]
crate::startup_resource!(GrpcServerProcess, CoreResources);
