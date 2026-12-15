//! The Responses dialect: OpenAI's `POST /responses` request and reply.
//!
//! The newer OpenAI models take it in place of chat completions, and a
//! gateway may serve a model on it alone: Copilot answers a chat-completions
//! call for one of them with `unsupported_api_for_model`, and serves xAI's
//! and Microsoft's coding models the same way.
//!
//! A [`Request`] maps onto it item by item. The leading system messages
//! become `instructions`; a user message is an item with `input_text` and
//! `input_image` parts; an assistant message is an item with its text,
//! followed by one `function_call` item per tool call; a tool result is a
//! `function_call_output`. The reply's `output` items fold back into one
//! [`Response`], read whole ([`response_from_value`]) or from the event
//! stream ([`stream_response`]).

use crate::http::{decode_error, parse_error_body};
use crate::sse::read_event_stream;
use crate::{
    CancelToken, EMPTY_ARGUMENTS, ImageContent, Message, ProviderError, Request, Response, Role,
    ToolCall, Usage,
};
use anyhow::Result;
use serde_json::{Map, Value, json};
use std::io::Read;

/// The smallest `max_output_tokens` the API takes; a smaller cap is
/// refused, so a request that asks for less gets this.
pub const MIN_OUTPUT_TOKENS: i32 = 16;

/// The longest reply id worth keeping. OpenAI's are short (`resp_...`);
/// a gateway's can be an opaque blob of several hundred characters, which
/// names nothing a person could look up.
const MAX_ID_CHARS: usize = 128;

/// What goes on the wire besides the request's messages and tools.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wire<'a> {
    /// Ask for the reply as an event stream.
    pub stream: bool,
    /// The reasoning effort to send; empty sends none (the model's own).
    pub effort: &'a str,
    /// The temperature to send; `None` for a model that refuses the field.
    pub temperature: Option<f64>,
}

/// The JSON body of one call.
pub fn request_body(req: &Request, wire: &Wire<'_>) -> Value {
    let lead = req
        .messages
        .iter()
        .take_while(|m| m.role == Role::System)
        .count();
    let instructions = req.messages[..lead]
        .iter()
        .map(|m| m.content.as_str())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut input = Vec::new();
    for m in &req.messages[lead..] {
        push_items(&mut input, m);
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    if !instructions.is_empty() {
        body.insert("instructions".into(), json!(instructions));
    }
    body.insert("input".into(), Value::Array(input));
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                    // Left out, the API reads the schema strictly and the
                    // model fills in every optional field.
                    "strict": false,
                })
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
        body.insert("tool_choice".into(), json!("auto"));
    }
    if req.max_tokens > 0 {
        body.insert(
            "max_output_tokens".into(),
            json!(req.max_tokens.max(MIN_OUTPUT_TOKENS)),
        );
    }
    if let Some(temperature) = wire.temperature {
        body.insert("temperature".into(), json!(temperature));
    }
    if !wire.effort.is_empty() {
        body.insert("reasoning".into(), json!({ "effort": wire.effort }));
    }
    body.insert("stream".into(), json!(wire.stream));
    // The history travels with every request; nothing is kept for it at
    // the vendor.
    body.insert("store".into(), json!(false));
    Value::Object(body)
}

fn push_items(input: &mut Vec<Value>, m: &Message) {
    match m.role {
        Role::System => push_message(input, "system", &m.content, &[]),
        Role::User => push_message(input, "user", &m.content, &m.images),
        Role::Assistant => {
            if !m.content.is_empty() {
                input.push(json!({
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": m.content }],
                }));
            }
            for tc in &m.tool_calls {
                let arguments = if tc.arguments.trim().is_empty() {
                    EMPTY_ARGUMENTS
                } else {
                    tc.arguments.as_str()
                };
                input.push(json!({
                    "type": "function_call",
                    "call_id": tc.id,
                    "name": tc.name,
                    "arguments": arguments,
                }));
            }
        }
        Role::Tool => {
            input.push(json!({
                "type": "function_call_output",
                "call_id": m.tool_call_id,
                "output": m.content,
            }));
            // A tool result takes text only; its pictures follow as the
            // user's.
            push_message(input, "user", "", &m.images);
        }
    }
}

/// One message item; nothing when it has neither text nor pictures.
fn push_message(input: &mut Vec<Value>, role: &str, text: &str, images: &[ImageContent]) {
    let mut parts = Vec::with_capacity(images.len() + 1);
    if !text.is_empty() {
        parts.push(json!({ "type": "input_text", "text": text }));
    }
    for img in images {
        parts.push(json!({
            "type": "input_image",
            "image_url": format!("data:{};base64,{}", img.media_type, img.data),
        }));
    }
    if !parts.is_empty() {
        input.push(json!({ "role": role, "content": parts }));
    }
}

/// The reply in a response object: the text of its message items joined,
/// its function calls as tool calls. `finish_reason` speaks the chat
/// dialect's words, which the callers already know: `tool_calls` when the
/// model asked for a tool, `length` when the output cap cut the reply,
/// else `stop`. A response that failed, or an error envelope in its
/// place, is the vendor's error.
pub fn response_from_value(provider: &str, v: &Value) -> Result<Response> {
    if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
        return Err(vendor_error(provider, err).into());
    }
    let status = v.get("status").and_then(Value::as_str).unwrap_or_default();
    if matches!(status, "failed" | "cancelled") {
        return Err(ProviderError::new(
            provider,
            0,
            status,
            format!("the response {status}"),
            status == "failed",
        )
        .into());
    }
    let Some(items) = v.get("output").and_then(Value::as_array) else {
        return Err(decode_error(provider, "the response carries no output").into());
    };
    let mut msg = Message::new(Role::Assistant);
    let mut texts: Vec<String> = Vec::new();
    for item in items {
        match item.get("type").and_then(Value::as_str).unwrap_or_default() {
            "message" => {
                let text = message_text(item);
                if !text.is_empty() {
                    texts.push(text);
                }
            }
            "function_call" => {
                let field = |key: &str| {
                    item.get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                let arguments = field("arguments");
                msg.tool_calls.push(ToolCall {
                    id: field("call_id"),
                    name: field("name"),
                    arguments: if arguments.trim().is_empty() {
                        EMPTY_ARGUMENTS.to_string()
                    } else {
                        arguments
                    },
                });
            }
            // Reasoning items and the vendor's own tool items carry
            // nothing the caller takes.
            _ => {}
        }
    }
    msg.content = texts.join("\n");
    let cut = v
        .get("incomplete_details")
        .and_then(|d| d.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let finish_reason = match (status, cut) {
        ("incomplete", "max_output_tokens") => "length",
        ("incomplete", reason) if !reason.is_empty() => reason,
        ("incomplete", _) => "length",
        _ if !msg.tool_calls.is_empty() => "tool_calls",
        _ => "stop",
    }
    .to_string();
    let count = |key: &str| {
        v.get("usage")
            .and_then(|u| u.get(key))
            .and_then(Value::as_i64)
            .map_or(0, |n| i32::try_from(n).unwrap_or(i32::MAX))
    };
    let id = v.get("id").and_then(Value::as_str).unwrap_or_default();
    Ok(Response {
        message: Some(msg),
        finish_reason,
        choices: 1,
        usage: Usage {
            prompt_tokens: count("input_tokens"),
            completion_tokens: count("output_tokens"),
            cost: 0.0,
        },
        model: v
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        request_id: if id.len() <= MAX_ID_CHARS {
            id.to_string()
        } else {
            String::new()
        },
    })
}

/// The text of a message item: its `output_text` parts, and a `refusal`
/// part's words, which are the model's answer when it declines.
fn message_text(item: &Value) -> String {
    let mut text = String::new();
    for part in item
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let key = match part.get("type").and_then(Value::as_str).unwrap_or_default() {
            "output_text" => "text",
            "refusal" => "refusal",
            _ => continue,
        };
        text.push_str(part.get(key).and_then(Value::as_str).unwrap_or_default());
    }
    text
}

/// The vendor's error from an error object or an `error` stream event.
/// A server-side failure and a rate limit may be asked again; a refusal
/// of the request may not.
fn vendor_error(provider: &str, err: &Value) -> ProviderError {
    let (code, msg) = parse_error_body(err.to_string().as_bytes());
    let msg = if msg.is_empty() { err.to_string() } else { msg };
    let retryable = matches!(code.as_str(), "server_error" | "rate_limit_exceeded");
    ProviderError::new(provider, 0, &code, &msg, retryable)
}

/// Reads a streamed reply to the end: each piece of text goes to `on_text`
/// as it arrives, and the response the last event carries comes back
/// folded like a whole reply. The stream has no end marker: it is over
/// when the body ends, and whole when `response.completed` (or
/// `response.incomplete`, a reply the output cap cut) arrived. A body
/// that ends before that is not a reply: before any text was shown it is
/// `stream_incomplete`, retryable, so the provider asks again; after text
/// was shown it is `stream_interrupted`, not retryable, because the
/// caller would show the text twice.
pub fn stream_response(
    provider: &str,
    cancel: &CancelToken,
    body: impl Read,
    max_bytes: usize,
    on_text: &mut dyn FnMut(&str),
) -> Result<Response> {
    let mut shown = false;
    let mut events = 0usize;
    let mut items: Vec<Value> = Vec::new();
    let mut last: Option<Value> = None;
    let read = read_event_stream(provider, cancel, body, max_bytes, &mut |data| {
        let event: Value = serde_json::from_str(data).map_err(|e| decode_error(provider, e))?;
        events += 1;
        match event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "response.output_text.delta" | "response.refusal.delta" => {
                if let Some(text) = event.get("delta").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    shown = true;
                    on_text(text);
                }
            }
            "response.output_item.done" => {
                if let Some(item) = event.get("item") {
                    items.push(item.clone());
                }
            }
            "response.completed" | "response.incomplete" | "response.failed" => {
                last = event.get("response").cloned();
            }
            "error" => {
                let err = event.get("error").filter(|e| !e.is_null());
                return Err(vendor_error(provider, err.unwrap_or(&event)).into());
            }
            _ => {}
        }
        Ok(())
    });
    let interrupted = |why: String| {
        ProviderError::new(
            provider,
            0,
            "stream_interrupted",
            format!("the reply stopped part way: {why}"),
            false,
        )
    };
    if let Err(err) = read {
        if shown && crate::is_retryable(&err) {
            return Err(interrupted(err.to_string()).into());
        }
        return Err(err);
    }
    let Some(mut response) = last else {
        if events == 0 {
            return Err(decode_error(provider, "the event stream carried no events").into());
        }
        let missing = "the stream ended before response.completed";
        return Err(if shown {
            interrupted(missing.to_string())
        } else {
            ProviderError::new(
                provider,
                0,
                "stream_incomplete",
                format!("the reply ended before it was whole: {missing}"),
                true,
            )
        }
        .into());
    };
    // The last event repeats every item; one that does not still has the
    // items that arrived on the way.
    let empty = response
        .get("output")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty);
    if empty
        && !items.is_empty()
        && let Some(obj) = response.as_object_mut()
    {
        obj.insert("output".into(), Value::Array(items));
    }
    response_from_value(provider, &response)
}

/// Whether a vendor error refuses the request field `name` for the model
/// ("Unsupported parameter: 'temperature' is not supported with this
/// model."): the caller sends the request again without it.
pub fn refused_parameter(err: &ProviderError, name: &str) -> bool {
    let low = err.message.to_ascii_lowercase();
    err.status == 400
        && low.contains(&format!("'{}'", name.to_ascii_lowercase()))
        && (low.contains("unsupported parameter") || low.contains("not supported"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Tool, is_retryable, provider_error};

    fn message(role: Role, content: &str) -> Message {
        Message {
            content: content.to_string(),
            ..Message::new(role)
        }
    }

    fn stream(lines: &[String]) -> std::io::Cursor<String> {
        std::io::Cursor::new(lines.join("\n\n") + "\n\n")
    }

    fn event(value: Value) -> String {
        format!(
            "event: {}\ndata: {}",
            value["type"].as_str().unwrap_or_default(),
            value
        )
    }

    #[test]
    fn a_request_becomes_instructions_items_tools_and_caps() {
        let mut asked = message(Role::Assistant, "I will list them.");
        asked.tool_calls = vec![
            ToolCall {
                id: "call_1".into(),
                name: "bash".into(),
                arguments: "{\"command\":\"ls\"}".into(),
            },
            ToolCall {
                id: "call_2".into(),
                name: "plan".into(),
                arguments: String::new(),
            },
        ];
        let mut result = message(Role::Tool, "a.txt");
        result.tool_call_id = "call_1".into();
        let mut seen = message(Role::User, "And this picture?");
        seen.images = vec![ImageContent {
            media_type: "image/png".into(),
            data: "QUJD".into(),
        }];
        let req = Request {
            model: "gpt-6.3-astra".into(),
            messages: vec![
                message(Role::System, "You are terse."),
                message(Role::System, "Use the tools."),
                message(Role::User, "List the files."),
                asked,
                result,
                message(Role::System, "A note from the harness."),
                seen,
                message(Role::User, ""),
            ],
            tools: vec![Tool {
                name: "bash".into(),
                description: "Run a command.".into(),
                parameters: json!({"type": "object"}),
            }],
            max_tokens: 8,
            ..Request::default()
        };
        let body = request_body(
            &req,
            &Wire {
                stream: true,
                effort: "high",
                temperature: Some(0.2),
            },
        );
        assert_eq!(
            body,
            json!({
                "model": "gpt-6.3-astra",
                "instructions": "You are terse.\n\nUse the tools.",
                "input": [
                    {"role": "user", "content": [{"type": "input_text", "text": "List the files."}]},
                    {"role": "assistant", "content": [{"type": "output_text", "text": "I will list them."}]},
                    {"type": "function_call", "call_id": "call_1", "name": "bash", "arguments": "{\"command\":\"ls\"}"},
                    {"type": "function_call", "call_id": "call_2", "name": "plan", "arguments": "{}"},
                    {"type": "function_call_output", "call_id": "call_1", "output": "a.txt"},
                    {"role": "system", "content": [{"type": "input_text", "text": "A note from the harness."}]},
                    {"role": "user", "content": [
                        {"type": "input_text", "text": "And this picture?"},
                        {"type": "input_image", "image_url": "data:image/png;base64,QUJD"},
                    ]},
                ],
                "tools": [{
                    "type": "function",
                    "name": "bash",
                    "description": "Run a command.",
                    "parameters": {"type": "object"},
                    "strict": false,
                }],
                "tool_choice": "auto",
                "max_output_tokens": 16,
                "temperature": 0.2,
                "reasoning": {"effort": "high"},
                "stream": true,
                "store": false,
            })
        );
    }

    #[test]
    fn a_bare_request_sends_no_optional_field() {
        let req = Request {
            model: "m".into(),
            messages: vec![message(Role::User, "Hello.")],
            ..Request::default()
        };
        assert_eq!(
            request_body(&req, &Wire::default()),
            json!({
                "model": "m",
                "input": [{"role": "user", "content": [{"type": "input_text", "text": "Hello."}]}],
                "stream": false,
                "store": false,
            })
        );
    }

    #[test]
    fn a_reply_folds_text_tool_calls_usage_and_the_finish_reason() {
        let whole = json!({
            "id": "resp_1",
            "model": "gpt-6.3-astra",
            "status": "completed",
            "incomplete_details": null,
            "output": [
                {"type": "reasoning", "summary": []},
                {"type": "message", "role": "assistant", "content": [
                    {"type": "output_text", "text": "Listing "},
                    {"type": "output_text", "text": "now."},
                ]},
                {"type": "function_call", "call_id": "call_9", "name": "bash", "arguments": "{\"command\":\"ls -A\"}"},
                {"type": "function_call", "call_id": "call_10", "name": "plan", "arguments": ""},
            ],
            "usage": {"input_tokens": 65, "output_tokens": 20, "total_tokens": 85},
        });
        let resp = response_from_value("v", &whole).unwrap();
        let msg = resp.message.unwrap();
        assert_eq!(msg.content, "Listing now.");
        assert_eq!(
            msg.tool_calls,
            vec![
                ToolCall {
                    id: "call_9".into(),
                    name: "bash".into(),
                    arguments: "{\"command\":\"ls -A\"}".into(),
                },
                ToolCall {
                    id: "call_10".into(),
                    name: "plan".into(),
                    arguments: "{}".into(),
                },
            ]
        );
        assert_eq!(resp.finish_reason, "tool_calls");
        assert_eq!(resp.usage.prompt_tokens, 65);
        assert_eq!(resp.usage.completion_tokens, 20);
        assert_eq!(resp.model, "gpt-6.3-astra");
        assert_eq!(resp.request_id, "resp_1");
        assert_eq!(resp.choices, 1);

        let plain = json!({
            "id": "x".repeat(400),
            "status": "completed",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": "ok"}]}],
        });
        let resp = response_from_value("v", &plain).unwrap();
        assert_eq!(resp.finish_reason, "stop");
        assert_eq!(resp.request_id, "", "a gateway's opaque blob is not an id");
    }

    #[test]
    fn a_reply_the_output_cap_cut_finishes_with_length() {
        // What the API answers when reasoning used up a small cap: no
        // message at all, status incomplete.
        let cut = json!({
            "status": "incomplete",
            "incomplete_details": {"reason": "max_output_tokens"},
            "output": [{"type": "reasoning", "summary": []}],
            "usage": {"input_tokens": 13, "output_tokens": 16},
        });
        let resp = response_from_value("v", &cut).unwrap();
        assert_eq!(resp.finish_reason, "length");
        assert_eq!(resp.message.unwrap().content, "");

        let filtered = json!({
            "status": "incomplete",
            "incomplete_details": {"reason": "content_filter"},
            "output": [],
        });
        assert_eq!(
            response_from_value("v", &filtered).unwrap().finish_reason,
            "content_filter"
        );
    }

    #[test]
    fn a_failed_response_and_an_error_envelope_are_the_vendors_error() {
        let failed = json!({
            "status": "failed",
            "error": {"code": "server_error", "message": "The model overloaded."},
            "output": [],
        });
        let err = response_from_value("v", &failed).unwrap_err();
        let perr = provider_error(&err).unwrap();
        assert_eq!(perr.code, "server_error");
        assert_eq!(perr.message, "The model overloaded.");
        assert!(perr.retryable);

        let refused = json!({"error": {"code": "invalid_prompt", "message": "No."}});
        let err = response_from_value("v", &refused).unwrap_err();
        assert!(!is_retryable(&err));

        let err = response_from_value("v", &json!({"status": "completed"})).unwrap_err();
        assert_eq!(provider_error(&err).unwrap().code, "decode");
    }

    #[test]
    fn a_stream_shows_text_as_it_arrives_and_folds_the_last_event() {
        let body = stream(&[
            event(json!({"type": "response.created", "response": {"status": "in_progress"}})),
            event(json!({"type": "response.output_text.delta", "delta": "Total: "})),
            event(json!({"type": "response.output_text.delta", "delta": "3 files."})),
            event(json!({"type": "response.completed", "response": {
                "id": "resp_2",
                "model": "m",
                "status": "completed",
                "output": [{"type": "message", "content": [{"type": "output_text", "text": "Total: 3 files."}]}],
                "usage": {"input_tokens": 111, "output_tokens": 22},
            }})),
        ]);
        let mut shown = String::new();
        let resp = stream_response("v", &CancelToken::new(), body, 1 << 20, &mut |t| {
            shown.push_str(t);
        })
        .unwrap();
        assert_eq!(shown, "Total: 3 files.");
        assert_eq!(resp.message.unwrap().content, "Total: 3 files.");
        assert_eq!(resp.finish_reason, "stop");
        assert_eq!(resp.usage.prompt_tokens, 111);
        assert_eq!(resp.usage.completion_tokens, 22);
    }

    #[test]
    fn a_stream_whose_last_event_repeats_nothing_keeps_the_items_that_arrived() {
        let body = stream(&[
            event(json!({"type": "response.function_call_arguments.delta", "delta": "{\"comm"})),
            event(json!({"type": "response.output_item.done", "item": {
                "type": "function_call", "call_id": "call_3", "name": "bash", "arguments": "{\"command\":\"ls\"}",
            }})),
            event(
                json!({"type": "response.completed", "response": {"status": "completed", "output": []}}),
            ),
        ]);
        let mut shown = String::new();
        let resp = stream_response("v", &CancelToken::new(), body, 1 << 20, &mut |t| {
            shown.push_str(t);
        })
        .unwrap();
        assert_eq!(shown, "", "tool arguments are not text to show");
        let msg = resp.message.unwrap();
        assert_eq!(msg.tool_calls.len(), 1);
        assert_eq!(msg.tool_calls[0].id, "call_3");
        assert_eq!(resp.finish_reason, "tool_calls");
    }

    #[test]
    fn a_stream_that_ends_early_is_retried_only_before_any_text_was_shown() {
        let quiet = stream(&[event(
            json!({"type": "response.created", "response": {"status": "in_progress"}}),
        )]);
        let err =
            stream_response("v", &CancelToken::new(), quiet, 1 << 20, &mut |_| {}).unwrap_err();
        assert_eq!(provider_error(&err).unwrap().code, "stream_incomplete");
        assert!(is_retryable(&err));

        let spoken = stream(&[event(
            json!({"type": "response.output_text.delta", "delta": "Half a"}),
        )]);
        let err =
            stream_response("v", &CancelToken::new(), spoken, 1 << 20, &mut |_| {}).unwrap_err();
        assert_eq!(provider_error(&err).unwrap().code, "stream_interrupted");
        assert!(!is_retryable(&err));

        let nothing = std::io::Cursor::new(String::new());
        let err =
            stream_response("v", &CancelToken::new(), nothing, 1 << 20, &mut |_| {}).unwrap_err();
        assert_eq!(provider_error(&err).unwrap().code, "decode");
    }

    #[test]
    fn a_stream_reports_a_cut_reply_and_the_vendors_error() {
        let cut = stream(&[event(json!({"type": "response.incomplete", "response": {
            "status": "incomplete",
            "incomplete_details": {"reason": "max_output_tokens"},
            "output": [{"type": "reasoning"}],
        }}))]);
        let resp = stream_response("v", &CancelToken::new(), cut, 1 << 20, &mut |_| {}).unwrap();
        assert_eq!(resp.finish_reason, "length");

        let failed = stream(&[event(
            json!({"type": "error", "code": "invalid_prompt", "message": "Not that."}),
        )]);
        let err =
            stream_response("v", &CancelToken::new(), failed, 1 << 20, &mut |_| {}).unwrap_err();
        let perr = provider_error(&err).unwrap();
        assert_eq!(perr.code, "invalid_prompt");
        assert_eq!(perr.message, "Not that.");
    }

    #[test]
    fn a_refused_parameter_is_told_from_other_refusals() {
        let refused = ProviderError::new(
            "v",
            400,
            "invalid_request_body",
            "Unsupported parameter: 'temperature' is not supported with this model.",
            false,
        );
        assert!(refused_parameter(&refused, "temperature"));
        assert!(!refused_parameter(&refused, "top_p"));
        let other = ProviderError::new(
            "v",
            400,
            "invalid_request_body",
            "Invalid 'max_output_tokens': integer below minimum value.",
            false,
        );
        assert!(!refused_parameter(&other, "max_output_tokens"));
        let later = ProviderError::new("v", 500, "", "'temperature' is not supported", true);
        assert!(!refused_parameter(&later, "temperature"));
    }
}
