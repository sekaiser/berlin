use std::process::Child;

pub struct Server(pub Child);

impl Server {
    pub fn stop(mut self) {
        #[cfg(unix)]
        {
            use std::{
                process::Command,
                thread,
                time::{Duration, Instant},
            };

            assert!(
                self.0.try_wait().unwrap().is_none(),
                "preview exited before shutdown"
            );
            let signal = Command::new("kill")
                .args(["-s", "INT", &self.0.id().to_string()])
                .status()
                .unwrap();
            assert!(signal.success(), "unable to interrupt preview: {signal}");
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(status) = self.0.try_wait().unwrap() {
                    assert!(status.success(), "preview exited with {status}");
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "preview did not stop after SIGINT"
                );
                thread::sleep(Duration::from_millis(50));
            }
        }
        #[cfg(not(unix))]
        {
            self.0.kill().unwrap();
            self.0.wait().unwrap();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
