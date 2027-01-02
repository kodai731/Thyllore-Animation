use std::fs::File;
use std::process::Stdio;
use std::thread::JoinHandle;

use thyllore_grpc_client::TrainingServerProcess;

const STDOUT_LOG_PATH: &str = "log/grpc_server_stdout.txt";
const STDERR_LOG_PATH: &str = "log/grpc_server_stderr.txt";

#[derive(Default)]
enum ServerLifecycle {
    #[default]
    Stopped,
    Running(TrainingServerProcess),
    Stopping {
        exit: JoinHandle<()>,
        after_stop: AfterStop,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterStop {
    StayStopped,
    Relaunch,
}

#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct GrpcServerProcess {
    lifecycle: ServerLifecycle,
    pub last_error: Option<String>,
}

impl GrpcServerProcess {
    /// A server that is still stopping is launched again once it exited (`finish_stop`).
    pub fn start(&mut self) -> Result<(), String> {
        if self.is_running() {
            return Err("Server is already running".to_string());
        }
        self.last_error = None;

        if let ServerLifecycle::Stopping { after_stop, .. } = &mut self.lifecycle {
            *after_stop = AfterStop::Relaunch;
            return Ok(());
        }
        self.launch()
    }

    fn launch(&mut self) -> Result<(), String> {
        let stdout_file = File::create(STDOUT_LOG_PATH)
            .map_err(|e| format!("Failed to create stdout log: {}", e))?;
        let stderr_file = File::create(STDERR_LOG_PATH)
            .map_err(|e| format!("Failed to create stderr log: {}", e))?;

        let process =
            TrainingServerProcess::launch(Stdio::from(stdout_file), Stdio::from(stderr_file))?;

        log!("gRPC server started (pid={})", process.id());
        self.lifecycle = ServerLifecycle::Running(process);
        Ok(())
    }

    pub fn stop(&mut self) {
        self.lifecycle = match std::mem::take(&mut self.lifecycle) {
            ServerLifecycle::Stopped => ServerLifecycle::Stopped,
            ServerLifecycle::Running(process) => {
                log!("gRPC server asked to stop (pid={})", process.id());
                ServerLifecycle::Stopping {
                    exit: process.stop_in_background(),
                    after_stop: AfterStop::StayStopped,
                }
            }
            ServerLifecycle::Stopping { exit, .. } => ServerLifecycle::Stopping {
                exit,
                after_stop: AfterStop::StayStopped,
            },
        };
    }

    pub fn is_running(&mut self) -> bool {
        let ServerLifecycle::Running(process) = &mut self.lifecycle else {
            return false;
        };
        let exit_status = match process.poll_exit_status() {
            Ok(None) => return true,
            Ok(Some(status)) => Some(status),
            Err(_) => None,
        };

        if let Some(status) = exit_status.filter(|status| !status.success()) {
            let last_line = read_last_stderr_line();
            log_error!("gRPC server exited with {}: {}", status, last_line);
            self.last_error = Some(last_line);
        }
        self.stop();
        false
    }

    pub fn is_stopping(&self) -> bool {
        matches!(self.lifecycle, ServerLifecycle::Stopping { .. })
    }

    /// Once the stopping server exited, the server is stopped, or launched again when a start asked for it.
    pub fn finish_stop(&mut self) {
        let ServerLifecycle::Stopping { exit, after_stop } = &self.lifecycle else {
            return;
        };
        if !exit.is_finished() {
            return;
        }
        let after_stop = *after_stop;
        self.lifecycle = ServerLifecycle::Stopped;

        if after_stop == AfterStop::StayStopped {
            return;
        }
        if let Err(error) = self.launch() {
            log_error!("Failed to start gRPC server: {}", error);
            self.last_error = Some(error);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn stopping_server() -> GrpcServerProcess {
        GrpcServerProcess {
            lifecycle: ServerLifecycle::Stopping {
                exit: std::thread::spawn(|| ()),
                after_stop: AfterStop::StayStopped,
            },
            last_error: None,
        }
    }

    fn wait_until_exited(server: &GrpcServerProcess) {
        while let ServerLifecycle::Stopping { exit, .. } = &server.lifecycle {
            if exit.is_finished() {
                return;
            }
            std::thread::yield_now();
        }
    }

    fn after_stop_of(server: &GrpcServerProcess) -> Option<AfterStop> {
        match &server.lifecycle {
            ServerLifecycle::Stopping { after_stop, .. } => Some(*after_stop),
            ServerLifecycle::Stopped | ServerLifecycle::Running(_) => None,
        }
    }

    #[test]
    fn a_start_of_a_stopping_server_waits_for_its_exit() {
        let mut server = stopping_server();

        let started = server.start();

        assert!(started.is_ok());
        assert!(server.is_stopping());
        assert!(after_stop_of(&server) == Some(AfterStop::Relaunch));
    }

    #[test]
    fn a_stop_takes_back_the_start_asked_of_a_stopping_server() {
        let mut server = stopping_server();
        server.start().expect("start is queued");

        server.stop();

        assert!(after_stop_of(&server) == Some(AfterStop::StayStopped));
    }

    #[test]
    fn a_stopping_server_is_stopped_once_it_exited() {
        let mut server = stopping_server();
        wait_until_exited(&server);

        server.finish_stop();

        assert!(!server.is_stopping());
        assert!(!server.is_running());
    }
}
