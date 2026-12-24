//! `terramantle mcp` — the MCP server an agent talks to, on stdin and stdout.
//!
//! It is a bridge. The Worker owns the tools and skills (`POST /mcp/{org}`), so a
//! new one needs no new CLI. This adds three things the Worker cannot:
//!
//! * the person's sign-in, refreshed as it runs out, which the agent never sees;
//! * `download_module`, because a module has to land on this machine's disk;
//! * `test_policy`, because a draft is tried here before it is saved.
//!
//! STDOUT IS THE PROTOCOL. One JSON message a line and nothing else, ever.
//! Everything for a person goes to stderr.

use std::io::{BufRead, Write};

use serde_json::{json, Value};
use tm_api::{ApiError, Client};

use crate::cli::Cli;
use crate::commands::CmdResult;
use crate::discovery::client_and_org;
use crate::mcp_local;

/// The server's halves of the two local tools. An agent with this CLI is shown
/// the local tool in place of the half.
pub const LINK_TOOL: &str = "get_module_download";
pub const INPUT_TOOL: &str = "get_plan_policy_input";

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT: &str = "io.modelcontextprotocol/clientInfo";

pub fn serve(cli: &Cli) -> CmdResult {
    let (client, org) = match client_and_org(cli) {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    eprintln!("terramantle mcp: connected to org '{org}'. Waiting for an agent on stdin.");
    let mut bridge = Bridge {
        remote: Http { cli, client },
        org,
        client_name: None,
    };
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = bridge.answer(&line) {
            let mut out = stdout.lock();
            // `to_string` never puts a raw newline in a message.
            writeln!(out, "{answer}")?;
            out.flush()?;
        }
    }
    Ok(0)
}

/// Where a request is sent. A trait so that the bridge is tested without a network.
pub trait Remote {
    fn send(
        &mut self,
        org: &str,
        body: &str,
        headers: &[(&str, &str)],
    ) -> Result<(u16, String), ApiError>;
}

struct Http<'a> {
    cli: &'a Cli,
    client: Client,
}

impl Remote for Http<'_> {
    fn send(
        &mut self,
        org: &str,
        body: &str,
        headers: &[(&str, &str)],
    ) -> Result<(u16, String), ApiError> {
        match self.client.mcp(org, body, headers) {
            // A person's token refreshes inside the client. A bot's has no
            // refresh, and an agent session can outlive its 12 hours, so sign in
            // again once.
            Err(e) if e.status() == Some(401) => {
                let fresh = crate::auth::auth_context(self.cli)
                    .and_then(|ctx| crate::auth::api_client(&ctx));
                match fresh {
                    Ok(c) => {
                        self.client = c;
                        self.client.mcp(org, body, headers)
                    }
                    Err(_) => Err(e),
                }
            }
            other => other,
        }
    }
}

pub struct Bridge<R: Remote> {
    pub remote: R,
    pub org: String,
    /// `name/version`, from `initialize`: older protocol versions say it once.
    pub client_name: Option<String>,
}

/// A tool answer the agent can read and act on.
pub fn tool_result(value: &Value, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": value.to_string() }], "isError": is_error })
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

impl<R: Remote> Bridge<R> {
    /// The answer to one line, or `None` for a notification.
    pub fn answer(&mut self, line: &str) -> Option<Value> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                return Some(
                    json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Not valid JSON" } }),
                )
            }
        };
        let id = msg.get("id").filter(|v| !v.is_null())?.clone();
        let method = msg["method"].as_str().unwrap_or_default().to_string();
        // The newer protocol names the client on every message and has no
        // `initialize`. Kept, so that the calls a local tool makes carry it too:
        // a module download with no agent on it is a hole in the audit log.
        if let Some(name) = client_name(&msg["params"]["_meta"][META_CLIENT]) {
            self.client_name = Some(name);
        }
        if method == "initialize" {
            self.client_name = client_name(&msg["params"]["clientInfo"]);
        }

        if method == "tools/call" {
            let args = &msg["params"]["arguments"];
            let local = match msg["params"]["name"].as_str() {
                Some(mcp_local::DOWNLOAD) => Some(mcp_local::download_module(self, args)),
                Some(mcp_local::TEST_POLICY) => Some(mcp_local::test_policy(self, args)),
                _ => None,
            };
            if let Some(result) = local {
                let (value, failed) = match result {
                    Ok(v) => (v, false),
                    Err(e) => (e.0, true),
                };
                let mut result = tool_result(&value, failed);
                if is_modern(&msg) {
                    result["resultType"] = json!("complete");
                }
                return Some(reply(&id, result));
            }
        }

        let mut answer = self.forward(&msg, &method, &id);
        if method == "tools/list" {
            if let Some(tools) = answer["result"]["tools"].as_array_mut() {
                mcp_local::replace_tools(tools);
            }
        }
        Some(answer)
    }

    /// Call one of the Worker's tools for a local tool that needs its answer.
    pub fn call_tool(&mut self, name: &str, args: Value) -> Result<Value, mcp_local::Failure> {
        let id = json!("local");
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } });
        let answer = self.forward(&msg, "tools/call", &id);
        let text = answer["result"]["content"][0]["text"].as_str();
        let value: Value = text
            .and_then(|t| serde_json::from_str(t).ok())
            .ok_or_else(|| {
                mcp_local::fail("internal_error", "Terramantle gave no usable answer.")
            })?;
        if answer["result"]["isError"].as_bool().unwrap_or(true) {
            return Err(mcp_local::Failure(value));
        }
        Ok(value)
    }

    fn forward(&mut self, msg: &Value, method: &str, id: &Value) -> Value {
        let params = &msg["params"];
        let meta = &params["_meta"];
        let client = client_name(&meta[META_CLIENT])
            .or_else(|| self.client_name.clone())
            .unwrap_or_default();
        let named = match method {
            "resources/read" => params["uri"].as_str(),
            "tools/call" | "prompts/get" => params["name"].as_str(),
            _ => None,
        };
        let mut headers = vec![("Mcp-Method", method), ("X-Mcp-Client", client.as_str())];
        if let Some(v) = meta[META_VERSION].as_str() {
            headers.push(("MCP-Protocol-Version", v));
        }
        if let Some(n) = named {
            headers.push(("Mcp-Name", n));
        }
        // A header value cannot hold these, and no real name does.
        headers.retain(|(_, v)| !v.is_empty() && v.bytes().all(|b| (32..127).contains(&b)));

        let (code, message) = match self.remote.send(&self.org, &msg.to_string(), &headers) {
            Ok((_, body)) => match serde_json::from_str::<Value>(&body) {
                Ok(v) if v.get("jsonrpc").is_some() => return v,
                // Refused before it was read as MCP: no grant, agents switched
                // off, a plan that has lapsed. It says why.
                Ok(v) => (
                    v["error"].as_str().unwrap_or("refused").to_string(),
                    v["message"]
                        .as_str()
                        .unwrap_or("Terramantle refused the request.")
                        .to_string(),
                ),
                Err(_) => (
                    "bad_response".to_string(),
                    "Terramantle's answer could not be read.".to_string(),
                ),
            },
            Err(e) if e.status() == Some(401) => (
                "not_signed_in".to_string(),
                "The Terramantle sign-in has run out. Ask the person to run `terramantle auth login`.".to_string(),
            ),
            Err(_) => (
                "unreachable".to_string(),
                "Terramantle could not be reached.".to_string(),
            ),
        };
        eprintln!("terramantle mcp: {method}: {message} ({code})");
        if method == "tools/call" {
            // A result, so that the agent reads it instead of calling the server broken.
            return reply(
                id,
                tool_result(&json!({ "error": code, "message": message }), true),
            );
        }
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message, "data": { "error": code } } })
    }
}

fn is_modern(msg: &Value) -> bool {
    msg["params"]["_meta"][META_VERSION].is_string()
}

fn client_name(info: &Value) -> Option<String> {
    let name = info["name"].as_str()?;
    Some(match info["version"].as_str() {
        // The separator is ours, so it cannot be in the name.
        Some(v) => format!("{}/{v}", name.replace('/', "-")),
        None => name.replace('/', "-"),
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Answers from a list, and remembers what it was sent.
    pub struct Fake {
        pub answers: Vec<(u16, Value)>,
        pub sent: Vec<(Value, Vec<(String, String)>)>,
    }
    impl Remote for Fake {
        fn send(
            &mut self,
            _: &str,
            body: &str,
            headers: &[(&str, &str)],
        ) -> Result<(u16, String), ApiError> {
            let headers = headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            self.sent
                .push((serde_json::from_str(body).unwrap(), headers));
            let (status, value) = self.answers.remove(0);
            Ok((status, value.to_string()))
        }
    }
    pub fn bridge(answers: Vec<(u16, Value)>) -> Bridge<Fake> {
        Bridge {
            remote: Fake {
                answers,
                sent: vec![],
            },
            org: "acme".into(),
            client_name: None,
        }
    }
    fn text(v: &Value) -> Value {
        serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn a_local_tools_own_call_names_the_agent_too() {
        let refused = json!({"jsonrpc":"2.0","id":"local","result":{"isError":true,"content":[{"type":"text","text":"{\"error\":\"x\"}"}]}});
        let mut b = bridge(vec![(200, refused)]);
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"download_module","arguments":{"module":"vpc/aws","version":"1.0.0"},
            "_meta":{ META_VERSION: "2026-07-28", META_CLIENT: {"name":"claude-code","version":"2.1"} }
        }});
        b.answer(&call.to_string()).unwrap();
        let (_, headers) = &b.remote.sent[0];
        assert!(
            headers.contains(&("X-Mcp-Client".into(), "claude-code/2.1".into())),
            "{headers:?}"
        );
    }

    #[test]
    fn forwards_the_message_and_names_the_client_it_was_told_once() {
        let mut b = bridge(vec![
            (200, json!({"jsonrpc":"2.0","id":1,"result":{}})),
            (200, json!({"jsonrpc":"2.0","id":2,"result":{"ok":true}})),
        ]);
        b.answer(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"claude-code","version":"2.1"}}}"#);
        let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find_exposure","arguments":{}}});
        assert_eq!(b.answer(&call.to_string()).unwrap()["result"]["ok"], true);
        let (body, headers) = &b.remote.sent[1];
        assert_eq!(body, &call);
        for want in [
            ("X-Mcp-Client", "claude-code/2.1"),
            ("Mcp-Method", "tools/call"),
            ("Mcp-Name", "find_exposure"),
        ] {
            assert!(
                headers.contains(&(want.0.into(), want.1.into())),
                "{headers:?}"
            );
        }
    }

    #[test]
    fn a_notification_is_not_answered_or_sent() {
        let mut b = bridge(vec![]);
        assert!(b
            .answer(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
        assert!(b.remote.sent.is_empty());
    }

    #[test]
    fn a_refusal_reaches_the_agent_as_something_it_can_read() {
        let refused = json!({"error":"agent_access_off","message":"Switched off."});
        let mut b = bridge(vec![(403, refused.clone()), (403, refused)]);
        let r = b
            .answer(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"x"}}"#)
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(text(&r)["error"], "agent_access_off");
        let r = b
            .answer(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .unwrap();
        assert_eq!(r["error"]["message"], "Switched off.");
    }

    #[test]
    fn the_local_tools_stand_in_for_the_halves_the_worker_offers() {
        let tools = json!([{"name":"find_exposure"},{"name":LINK_TOOL},{"name":INPUT_TOOL}]);
        let mut b = bridge(vec![(
            200,
            json!({"jsonrpc":"2.0","id":1,"result":{"tools":tools}}),
        )]);
        let r = b
            .answer(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
            .unwrap();
        let names: Vec<&str> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["find_exposure", "download_module", "test_policy"]);
    }

    #[test]
    fn a_header_cannot_be_split_by_a_name() {
        let mut b = bridge(vec![(200, json!({"jsonrpc":"2.0","id":1,"result":{}}))]);
        b.answer(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"a\r\nX-Evil: 1"}}).to_string());
        assert!(!b.remote.sent[0].1.iter().any(|(k, _)| k == "Mcp-Name"));
    }
}
