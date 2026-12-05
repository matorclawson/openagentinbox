use openagentinbox_telegram::{decode, Page};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};

#[derive(Deserialize)]
struct Request {
    op: String,
    status: Option<u16>,
    body: Option<String>,
    limit: Option<usize>,
    offset: Option<u64>,
}

#[derive(Serialize)]
struct Reply {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Page>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
}

fn handle(line: &str) -> Reply {
    let invalid = Reply {
        ok: false,
        result: None,
        error: Some("invalid"),
    };
    let Ok(request) = serde_json::from_str::<Request>(line) else {
        return invalid;
    };
    let result = match (request.op.as_str(), request.status, request.body) {
        ("close", _, _) => None,
        ("integrations_telegram_update_page", Some(status), Some(body)) => Some(decode(
            status,
            &body,
            request.limit.unwrap_or(100),
            request.offset,
        )),
        _ => return invalid,
    };
    Reply {
        ok: true,
        result,
        error: None,
    }
}

fn main() -> io::Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        serde_json::to_writer(&mut output, &handle(&line?))?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}
