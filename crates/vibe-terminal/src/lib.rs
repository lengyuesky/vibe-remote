//! 为每个交互终端持有 master，和观察者连接的生命周期分离。
use anyhow::{Result, ensure};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex},
    thread,
};
use tokio::sync::mpsc;

pub struct Terminal {
    master: Box<dyn MasterPty + Send>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    input: mpsc::Sender<Vec<u8>>,
    pub pid: Option<u32>,
}

pub enum Output {
    Data(String),
    Exit(bool),
}

fn size(rows: u16, cols: u16) -> Result<PtySize> {
    ensure!(
        (1..=500).contains(&rows) && (1..=1000).contains(&cols),
        "终端尺寸超出可用范围"
    );
    Ok(PtySize {
        rows,
        cols,
        ..Default::default()
    })
}

impl Terminal {
    pub fn start(
        program: &str,
        args: &[String],
        cwd: &Path,
        rows: u16,
        cols: u16,
    ) -> Result<(Self, mpsc::Receiver<Output>)> {
        let pair = native_pty_system().openpty(size(rows, cols)?)?;
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.cwd(cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let child = pair.slave.spawn_command(command)?;
        let pid = child.process_id();
        let child = Arc::new(Mutex::new(child));
        drop(pair.slave);
        let (write, mut commands) = mpsc::channel::<Vec<u8>>(128);
        let (events, output) = mpsc::channel(256);
        let terminal = Self {
            master: pair.master,
            child: child.clone(),
            input: write,
            pid,
        };
        // 慢速 PTY 写入只对单个终端反压，别的会话仍可处理审批。
        thread::spawn(move || {
            while let Some(bytes) = commands.blocking_recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            let mut pending = Vec::new();
            loop {
                let n = match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                pending.extend_from_slice(&buffer[..n]);
                let text = decode(&mut pending);
                if !text.is_empty() && events.blocking_send(Output::Data(text)).is_err() {
                    break;
                }
            }
            if !pending.is_empty() {
                let _ = events
                    .blocking_send(Output::Data(String::from_utf8_lossy(&pending).into_owned()));
            }
            // 输出可能比进程先关闭。等待时留出获取句柄的机会，以便用户仍可结束进程。
            let ok = loop {
                let result = child.lock().unwrap().try_wait();
                match result {
                    Ok(Some(status)) => break status.success(),
                    Ok(None) => thread::sleep(std::time::Duration::from_millis(25)),
                    Err(_) => break false,
                }
            };
            let _ = events.blocking_send(Output::Exit(ok));
        });
        Ok((terminal, output))
    }

    pub fn input(&self, data: &str) -> Result<()> {
        ensure!(data.len() <= 128 * 1024, "单次输入过长，请分段粘贴");
        self.input
            .try_send(data.as_bytes().to_vec())
            .map_err(|_| anyhow::anyhow!("终端已停止或输入队列已满"))
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        self.master.resize(size(rows, cols)?)
    }

    pub fn stop(&mut self) -> Result<()> {
        let mut child = self.child.lock().unwrap();
        if child.try_wait()?.is_none() {
            // 对进程句柄执行 kill，SIGHUP 被忽略时由 portable-pty 补发终止信号。
            child.kill()?;
            child.wait()?;
        }
        self.pid = None;
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if self.pid.is_some() {
            let _ = self.stop();
        }
    }
}

// 保留跨 read 的有效 UTF-8 前缀，替换真正的非法字节。
fn decode(bytes: &mut Vec<u8>) -> String {
    let mut rest = bytes.as_slice();
    let mut text = String::new();
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                rest = &[];
                break;
            }
            Err(err) => {
                let (valid, next) = rest.split_at(err.valid_up_to());
                text.push_str(std::str::from_utf8(valid).unwrap_or_default());
                rest = next;
                let Some(len) = err.error_len() else {
                    break;
                };
                text.push(char::REPLACEMENT_CHARACTER);
                rest = &rest[len..];
            }
        }
    }
    let n = bytes.len() - rest.len();
    bytes.drain(..n);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_text_and_control_sequences() {
        let mut bytes = Vec::new();
        let mut output = String::new();
        let original = "\x1b[0m你好🦀";
        for &byte in original.as_bytes() {
            bytes.push(byte);
            output.push_str(&decode(&mut bytes));
        }
        assert_eq!(output, original);
        assert_eq!(decode(&mut vec![0xff, 65]), "�A");
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn real_pty() -> Result<()> {
        let args = vec![
            "-c".into(),
            "read word && stty size && echo 你好-$word".into(),
        ];
        let (mut terminal, mut events) = Terminal::start("/bin/sh", &args, Path::new("/"), 24, 80)?;
        terminal.resize(40, 120)?;
        terminal.input("PTY\r")?;
        let mut text = String::new();
        while let Some(event) =
            tokio::time::timeout(std::time::Duration::from_secs(5), events.recv()).await?
        {
            match event {
                Output::Data(data) => text.push_str(&data),
                Output::Exit(ok) => {
                    assert!(ok);
                    terminal.pid = None;
                    break;
                }
            }
        }
        assert!(text.contains("40 120") && text.contains("你好-PTY"));
        Ok(())
    }
}
