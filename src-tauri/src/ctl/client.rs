//! The command-line side of `ultron ctl`: send one request, print one reply.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use super::{Request, pipe_name};

/// Windows error: every instance of the pipe is busy with another client.
const ERROR_PIPE_BUSY: i32 = 231;

/// Exit code 0: the command succeeded. 1: the app refused it. 2: the app could not be reached.
pub fn run(args: &[String]) -> ExitCode {
    attach_parent_console();
    match exchange(args) {
        Ok(reply) => {
            println!("{reply}");
            let ok = serde_json::from_str::<serde_json::Value>(&reply)
                .ok()
                .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
                .unwrap_or(false);
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            eprintln!("ultron ctl: {error}");
            ExitCode::from(2)
        }
    }
}

fn exchange(args: &[String]) -> io::Result<String> {
    let mut pipe = open_pipe(&pipe_name())?;
    let mut request = serde_json::to_vec(&Request {
        args: args.to_vec(),
    })?;
    request.push(b'\n');
    pipe.write_all(&request)?;
    pipe.flush()?;

    let mut reply = String::new();
    BufReader::new(pipe).read_line(&mut reply)?;
    if reply.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the app closed the connection without answering",
        ));
    }
    Ok(reply.trim_end().to_owned())
}

fn open_pipe(name: &str) -> io::Result<File> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match OpenOptions::new().read(true).write(true).open(name) {
            Ok(pipe) => return Ok(pipe),
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "Ultron is not running, or it runs without the control channel \
                     (release builds need to be started with --dev-ctl)",
                ));
            }
            Err(error) => return Err(error),
        }
    }
}

/// A release build is a GUI program and starts without a console. When it is run from a
/// terminal, this connects its output to that terminal. Output that the caller already
/// redirected (a pipe, a file) is left alone, otherwise the caller would read nothing.
fn attach_parent_console() {
    #[cfg(not(debug_assertions))]
    {
        use windows::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
        };
        // SAFETY: no pointers involved; failure (no parent console) is fine.
        unsafe {
            let has_output = GetStdHandle(STD_OUTPUT_HANDLE).is_ok_and(|out| !out.is_invalid());
            if !has_output {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}
