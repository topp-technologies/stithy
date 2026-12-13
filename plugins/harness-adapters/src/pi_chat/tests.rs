use super::*;

fn lines(said: &[String]) -> Vec<Value> {
    said.iter().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// The one line said to the agent.
fn to_agent(said: &Said) -> Value {
    assert!(said.to_client.is_empty(), "{said:?}");
    let [line] = lines(&said.to_agent).try_into().unwrap();
    line
}

/// The one line said to the client.
fn to_client(said: &Said) -> Value {
    assert!(said.to_agent.is_empty(), "{said:?}");
    let [line] = lines(&said.to_client).try_into().unwrap();
    line
}

/// pi's answer to the command it was sent.
fn reply(chat: &mut PiChat, command: &Value, data: Value) -> Said {
    chat.agent_said(
        &json!({"id": command["id"], "type": "response", "command": command["type"], "success": true, "data": data})
            .to_string(),
    )
}

/// Opened: initialize, then session/new and pi's three answers.
fn opened() -> PiChat {
    let mut chat = PiChat::new();
    let init = to_client(&chat.client_said(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#));
    assert_eq!(init["result"]["agentCapabilities"]["loadSession"], true);
    let get_state = to_agent(
        &chat.client_said(r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":"/w","mcpServers":[]}}"#),
    );
    assert_eq!(get_state["type"], "get_state");
    let models = to_agent(&reply(
        &mut chat,
        &get_state,
        json!({"sessionId": "s-1", "thinkingLevel": "medium", "model": {"provider": "fake", "id": "m1", "name": "M one"}}),
    ));
    assert_eq!(models["type"], "get_available_models");
    let levels = to_agent(&reply(
        &mut chat,
        &models,
        json!({"models": [{"provider": "fake", "id": "m1", "name": "M one"}, {"provider": "fake", "id": "m2", "name": "M two"}]}),
    ));
    let answer = to_client(&reply(&mut chat, &levels, json!({"levels": ["off", "low", "medium"]})));
    assert_eq!(answer["id"], 1);
    let result: stithy_core::acp::SessionResponse = serde_json::from_value(answer["result"].clone()).unwrap();
    assert_eq!(result.session_id, "s-1");
    let current = |category| {
        stithy_core::acp::option_of(&result.config_options, category)
            .and_then(|o| o.current())
            .map(str::to_owned)
    };
    assert_eq!(current("model").as_deref(), Some("fake/m1"));
    assert_eq!(current("thought_level").as_deref(), Some("medium"));
    assert_eq!(current("mode").as_deref(), Some("default"));
    assert_eq!(
        stithy_core::LearnedHarness::from_answer(&result)
            .and_then(|l| l.agent_plan_mode().map(str::to_owned))
            .as_deref(),
        Some("plan")
    );
    chat
}

#[test]
fn a_prompt_streams_back_and_ends_when_pi_settles() {
    let mut chat = opened();
    let prompt = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":"s-1","prompt":[{"type":"text","text":"hello"},{"type":"image","data":"AAA","mimeType":"image/png"}]}}"#,
    ));
    assert_eq!(
        (prompt["type"].as_str(), prompt["message"].as_str()),
        (Some("prompt"), Some("hello"))
    );
    assert_eq!(prompt["images"][0]["mimeType"], "image/png");
    assert!(
        reply(&mut chat, &prompt, json!({"disposition": "started"}))
            .to_client
            .is_empty()
    );

    let chunk = to_client(&chat.agent_said(
        r#"{"type":"message_update","assistantMessageEvent":{"type":"text_delta","contentIndex":0,"delta":"Hi"}}"#,
    ));
    assert_eq!(chunk["params"]["update"]["sessionUpdate"], "agent_message_chunk");
    assert_eq!(chunk["params"]["update"]["content"]["text"], "Hi");
    assert_eq!(chunk["params"]["sessionId"], "s-1");

    let start = to_client(&chat.agent_said(
        r#"{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{"command":"ls -la"}}"#,
    ));
    let call = &start["params"]["update"];
    assert_eq!(
        (
            call["sessionUpdate"].as_str(),
            call["kind"].as_str(),
            call["title"].as_str()
        ),
        (Some("tool_call"), Some("execute"), Some("ls -la"))
    );
    let end = to_client(&chat.agent_said(
        r#"{"type":"tool_execution_end","toolCallId":"c1","toolName":"bash","result":{"content":[{"type":"text","text":"a\nb"}]},"isError":false}"#,
    ));
    assert_eq!(end["params"]["update"]["status"], "completed");
    assert_eq!(end["params"]["update"]["content"][0]["content"]["text"], "a\nb");

    let done = to_client(&chat.agent_said(r#"{"type":"agent_settled","aborted":false}"#));
    assert_eq!(
        (done["id"].as_i64(), done["result"]["stopReason"].as_str()),
        (Some(2), Some("end_turn"))
    );
}

#[test]
fn a_cancelled_turn_and_a_failed_one_say_so() {
    let mut chat = opened();
    let prompt = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"prompt":[{"type":"text","text":"go"}]}}"#,
    ));
    reply(&mut chat, &prompt, json!({"disposition": "started"}));
    let abort = to_agent(&chat.client_said(r#"{"jsonrpc":"2.0","method":"session/cancel","params":{}}"#));
    assert_eq!(abort["type"], "abort");
    assert!(reply(&mut chat, &abort, Value::Null).to_client.is_empty());
    let done = to_client(&chat.agent_said(r#"{"type":"agent_settled","aborted":true}"#));
    assert_eq!(done["result"]["stopReason"], "cancelled");

    let prompt = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"prompt":[{"type":"text","text":"go"}]}}"#,
    ));
    reply(&mut chat, &prompt, json!({"disposition": "started"}));
    chat.agent_said(
        r#"{"type":"message_end","message":{"role":"assistant","stopReason":"error","errorMessage":"429 rate limit"}}"#,
    );
    let done = to_client(&chat.agent_said(r#"{"type":"agent_settled","aborted":false}"#));
    assert_eq!(
        (done["id"].as_i64(), done["error"]["message"].as_str()),
        (Some(4), Some("429 rate limit"))
    );
}

#[test]
fn the_extensions_question_is_a_permission_request() {
    let mut chat = opened();
    let title =
        json!({PERMISSION_KEY: {"toolCallId": "c2", "toolName": "edit", "input": {"path": "a.txt"}}}).to_string();
    let request = to_client(&chat.agent_said(
        &json!({"type": "extension_ui_request", "id": "u1", "method": "select", "title": title, "options": [ALLOW, ALWAYS, REJECT]})
            .to_string(),
    ));
    assert_eq!(request["method"], "session/request_permission");
    let call = &request["params"]["toolCall"];
    assert_eq!(
        (
            call["kind"].as_str(),
            call["title"].as_str(),
            call["toolCallId"].as_str()
        ),
        (Some("edit"), Some("Edit a.txt"), Some("c2"))
    );
    let permission: stithy_core::acp::PermissionRequest = serde_json::from_value(request["params"].clone()).unwrap();
    assert_eq!(permission.options.len(), 3);

    let answer = to_agent(&chat.client_said(
        &json!({"jsonrpc": "2.0", "id": request["id"], "result": {"outcome": {"outcome": "selected", "optionId": "always"}}})
            .to_string(),
    ));
    assert_eq!(
        answer,
        json!({"type": "extension_ui_response", "id": "u1", "value": ALWAYS})
    );

    // Another dialog has nobody to answer it.
    let dismissed = to_agent(&chat.agent_said(
        r#"{"type":"extension_ui_request","id":"u2","method":"confirm","title":"Clear?","message":"Sure?"}"#,
    ));
    assert_eq!(
        dismissed,
        json!({"type": "extension_ui_response", "id": "u2", "cancelled": true})
    );
    assert!(
        chat.agent_said(r#"{"type":"extension_ui_request","id":"u3","method":"notify","message":"hi"}"#)
            .to_agent
            .is_empty()
    );
}

#[test]
fn options_go_to_pi_as_its_commands() {
    let mut chat = opened();
    let set = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":5,"method":"session/set_config_option","params":{"configId":"model","value":"fake/m2"}}"#,
    ));
    assert_eq!(
        (set["type"].as_str(), set["provider"].as_str(), set["modelId"].as_str()),
        (Some("set_model"), Some("fake"), Some("m2"))
    );
    let answer = to_client(&reply(&mut chat, &set, json!({})));
    let options: Vec<stithy_core::acp::ConfigOption> =
        serde_json::from_value(answer["result"]["configOptions"].clone()).unwrap();
    assert_eq!(
        stithy_core::acp::option_of(&options, "model").and_then(|o| o.current()),
        Some("fake/m2")
    );

    let set = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":6,"method":"session/set_config_option","params":{"configId":"mode","value":"plan"}}"#,
    ));
    assert_eq!(
        (set["type"].as_str(), set["message"].as_str()),
        (Some("prompt"), Some("/stithy-mode plan"))
    );
    let answer = to_client(&reply(&mut chat, &set, json!({"disposition": "handled"})));
    assert_eq!(answer["id"], 6);

    let set = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":7,"method":"session/set_config_option","params":{"configId":"thinking","value":"low"}}"#,
    ));
    assert_eq!(
        set,
        json!({"type": "set_thinking_level", "level": "low", "id": set["id"]})
    );
    let failed = chat.agent_said(
        &json!({"id": set["id"], "type": "response", "command": "set_thinking_level", "success": false, "error": "no"})
            .to_string(),
    );
    assert_eq!(to_client(&failed)["error"]["message"], "no");
}
