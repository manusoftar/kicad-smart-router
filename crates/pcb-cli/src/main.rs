//! Sidecar executable. See `pcb_model::protocol` for the wire format.
//!
//! Usage:
//!   pcb-engine-cli version      print version info as JSON
//!   pcb-engine-cli optimize     read a Request (first stdin line), stream Events on stdout

use pcb_engine::{ENGINE_VERSION, EngineError, optimize};
use pcb_model::SCHEMA_VERSION;
use pcb_model::protocol::{ErrorCode, Event, PROTOCOL_VERSION, Request, VersionInfo};
use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn emit(ev: &Event) {
    let mut line = serde_json::to_string(ev).expect("Event serialises");
    line.push('\n');
    let mut out = std::io::stdout().lock();
    // A closed stdout means the host went away; there is nobody left to tell.
    let _ = out.write_all(line.as_bytes());
    let _ = out.flush();
}

fn fail(code: ErrorCode, message: impl Into<String>) -> ExitCode {
    emit(&Event::Error {
        code,
        message: message.into(),
    });
    ExitCode::from(2)
}

fn run_optimize() -> ExitCode {
    emit(&Event::Hello {
        protocol_version: PROTOCOL_VERSION,
        schema_version: SCHEMA_VERSION,
        engine_version: ENGINE_VERSION.into(),
    });

    let mut first = String::new();
    match std::io::stdin().lock().read_line(&mut first) {
        Ok(0) => {
            return fail(
                ErrorCode::BadRequest,
                "empty input: expected a Request on the first line",
            );
        }
        Ok(_) => {}
        Err(e) => return fail(ErrorCode::BadRequest, format!("cannot read stdin: {e}")),
    }
    if first.contains("\"cancel\"") && !first.contains("\"design\"") {
        return fail(
            ErrorCode::Cancelled,
            "cancelled before the request was read",
        );
    }
    let req: Request = match serde_json::from_str(&first) {
        Ok(r) => r,
        Err(e) => return fail(ErrorCode::BadRequest, format!("malformed request: {e}")),
    };
    if req.protocol_version != PROTOCOL_VERSION {
        return fail(
            ErrorCode::ProtocolVersion,
            format!(
                "request protocol {} but engine speaks {}",
                req.protocol_version, PROTOCOL_VERSION
            ),
        );
    }

    // Watch the rest of stdin for an explicit cancel line. EOF does not cancel.
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let cancel = Arc::clone(&cancel);
        std::thread::spawn(move || {
            // std's stdin buffer is process-global, so this sees whatever follows the first line.
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if line.contains("\"cancel\"") {
                    cancel.store(true, Ordering::Relaxed);
                    break;
                }
            }
        });
    }

    let result = optimize(&req.design, &req.config, &cancel, &mut |p| {
        emit(&Event::Progress {
            stage: p.stage,
            fraction: p.fraction,
            message: p.message,
        });
    });
    match result {
        Ok(solution) => {
            emit(&Event::Result { solution });
            ExitCode::SUCCESS
        }
        Err(EngineError::Cancelled) => fail(ErrorCode::Cancelled, "cancelled"),
        Err(e @ EngineError::InvalidDesign(_)) => fail(ErrorCode::InvalidDesign, e.to_string()),
    }
}

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("version") => {
            let v = VersionInfo {
                engine_version: ENGINE_VERSION.into(),
                protocol_version: PROTOCOL_VERSION,
                schema_version: SCHEMA_VERSION,
            };
            println!(
                "{}",
                serde_json::to_string(&v).expect("VersionInfo serialises")
            );
            ExitCode::SUCCESS
        }
        Some("optimize") => run_optimize(),
        _ => {
            eprintln!("usage: pcb-engine-cli <version|optimize>");
            ExitCode::from(64)
        }
    }
}
