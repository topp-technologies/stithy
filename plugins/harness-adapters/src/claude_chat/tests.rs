//! Lines as Claude Code 2.1 writes them (recorded, shortened).

use super::*;

fn lines(said: &[String]) -> Vec<Value> {
    said.iter().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn to_agent(said: &Said) -> Value {
    assert!(said.to_client.is_empty(), "{said:?}");
    let [line] = lines(&said.to_agent).try_into().unwrap();
    line
}

fn to_client(said: &Said) -> Value {
    assert!(said.to_agent.is_empty(), "{said:?}");
    let [line] = lines(&said.to_client).try_into().unwrap();
    line
}

const SESSION: &str = "6d49b697-e8f3-4977-b762-392773085686";

fn opened() -> ClaudeChat {
    let config = ClaudeChatConfig {
        session: SESSION.into(),
        model: Some("haiku".into()),
        effort: Some("high".into()),
    };
    let mut chat = ClaudeChat::new(&config.to_json()).unwrap();
    let init = to_client(&chat.client_said(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#));
    assert_eq!(init["result"]["agentCapabilities"]["loadSession"], true);
    let initialize = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":1,"method":"session/load","params":{"sessionId":"x","cwd":"/w","mcpServers":[]}}"#,
    ));
    assert_eq!(initialize["request"]["subtype"], "initialize");
    let answer = to_client(&chat.agent_said(
        &json!({"type": "control_response", "response": {"subtype": "success", "request_id": initialize["request_id"], "response": {
            "models": [
                {"value": "default", "displayName": "Default (recommended)", "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"]},
                {"value": "haiku", "displayName": "Haiku", "supportedEffortLevels": ["low", "medium", "high"]},
            ],
            "current_permission_mode": "default",
        }}})
        .to_string(),
    ));
    let result: stithy_core::acp::SessionResponse = serde_json::from_value(answer["result"].clone()).unwrap();
    assert_eq!(result.session_id, SESSION);
    let option = |category| {
        stithy_core::acp::option_of(&result.config_options, category)
            .unwrap()
            .clone()
    };
    assert_eq!(option("model").current(), Some("haiku"));
    assert_eq!(option("thought_level").current(), Some("high"));
    assert!(!option("thought_level").has("xhigh"), "Haiku's levels");
    assert_eq!(option("mode").current(), Some("default"));
    assert_eq!(
        stithy_core::LearnedHarness::from_answer(&result)
            .and_then(|l| l.agent_plan_mode().map(str::to_owned))
            .as_deref(),
        Some("plan")
    );
    chat
}

#[test]
fn a_turn_streams_asks_through_stithy_and_ends_with_the_result() {
    let mut chat = opened();
    let user = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":"s","prompt":[{"type":"text","text":"touch it"},{"type":"image","data":"AAA","mimeType":"image/png"}]}}"#,
    ));
    assert_eq!(
        (user["type"].as_str(), user["session_id"].as_str()),
        (Some("user"), Some(SESSION))
    );
    assert_eq!(
        user["message"]["content"][0],
        json!({"type": "text", "text": "touch it"})
    );
    assert_eq!(user["message"]["content"][1]["source"]["media_type"], "image/png");

    // The tool call comes whole with the assistant's message; a sub-agent's doesn't count.
    let call = to_client(&chat.agent_said(
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_01","name":"Bash","input":{"command":"touch made.txt","description":"Create"}}]},"parent_tool_use_id":null,"session_id":"s"}"#,
    ));
    let update = &call["params"]["update"];
    assert_eq!(
        (
            update["sessionUpdate"].as_str(),
            update["kind"].as_str(),
            update["title"].as_str()
        ),
        (Some("tool_call"), Some("execute"), Some("touch made.txt"))
    );
    assert!(
        chat.agent_said(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t9","name":"Read","input":{}}]},"parent_tool_use_id":"toolu_00"}"#)
            .to_client
            .is_empty()
    );

    let ask = to_client(&chat.agent_said(
        r#"{"type":"control_request","request_id":"0815","request":{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash","input":{"command":"touch made.txt","description":"Create"},"permission_suggestions":[],"tool_use_id":"toolu_01"}}"#,
    ));
    assert_eq!(ask["method"], "session/request_permission");
    let permission: stithy_core::acp::PermissionRequest = serde_json::from_value(ask["params"].clone()).unwrap();
    assert_eq!(
        (
            permission.tool_call.tool_call_id.as_str(),
            permission.tool_call.kind.as_deref()
        ),
        ("toolu_01", Some("execute"))
    );
    let allowed = to_agent(&chat.client_said(
        &json!({"jsonrpc": "2.0", "id": ask["id"], "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}).to_string(),
    ));
    assert_eq!(
        allowed,
        json!({"type": "control_response", "response": {"subtype": "success", "request_id": "0815", "response": {"behavior": "allow", "updatedInput": {"command": "touch made.txt", "description": "Create"}}}})
    );

    let result = to_client(&chat.agent_said(
        r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_01","type":"tool_result","content":"(Bash completed with no output)","is_error":false}]},"parent_tool_use_id":null}"#,
    ));
    assert_eq!(result["params"]["update"]["status"], "completed");
    assert_eq!(
        result["params"]["update"]["content"][0]["content"]["text"],
        "(Bash completed with no output)"
    );

    let text = to_client(&chat.agent_said(
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done."}},"parent_tool_use_id":null}"#,
    ));
    assert_eq!(text["params"]["update"]["content"]["text"], "Done.");
    // The whole message repeats the text: not again.
    assert!(
        chat.agent_said(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Done."}]},"parent_tool_use_id":null}"#
        )
        .to_client
        .is_empty()
    );
    let end = to_client(&chat.agent_said(
        r#"{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn","result":"Done.","session_id":"s"}"#,
    ));
    assert_eq!(
        (end["id"].as_i64(), end["result"]["stopReason"].as_str()),
        (Some(2), Some("end_turn"))
    );
}

#[test]
fn turned_down_cancelled_and_failed() {
    let mut chat = opened();
    chat.client_said(
        r#"{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"prompt":[{"type":"text","text":"edit"}]}}"#,
    );
    let ask = to_client(&chat.agent_said(
        r#"{"type":"control_request","request_id":"r9","request":{"subtype":"can_use_tool","tool_name":"Edit","input":{"file_path":"/w/a.txt","old_string":"a","new_string":"b"},"tool_use_id":"t2"}}"#,
    ));
    let call = &ask["params"]["toolCall"];
    assert_eq!(
        call["content"][0],
        json!({"type": "diff", "path": "/w/a.txt", "oldText": "a", "newText": "b"})
    );
    let denied = to_agent(&chat.client_said(
        &json!({"jsonrpc": "2.0", "id": ask["id"], "result": {"outcome": {"outcome": "selected", "optionId": "reject"}}}).to_string(),
    ));
    assert_eq!(denied["response"]["response"]["behavior"], "deny");

    let interrupt = to_agent(&chat.client_said(r#"{"jsonrpc":"2.0","method":"session/cancel","params":{}}"#));
    assert_eq!(interrupt["request"]["subtype"], "interrupt");
    let end = to_client(
        &chat.agent_said(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":""}"#),
    );
    assert_eq!(end["result"]["stopReason"], "cancelled");

    chat.client_said(
        r#"{"jsonrpc":"2.0","id":4,"method":"session/prompt","params":{"prompt":[{"type":"text","text":"go"}]}}"#,
    );
    let end = to_client(&chat.agent_said(
        r#"{"type":"result","subtype":"success","is_error":true,"result":"Claude usage limit reached. Your limit will reset at 5pm."}"#,
    ));
    assert_eq!(
        (end["id"].as_i64(), end["error"]["message"].as_str()),
        (
            Some(4),
            Some("Claude usage limit reached. Your limit will reset at 5pm.")
        )
    );

    // What Stithy doesn't serve hears no, so Claude doesn't wait.
    let no = to_agent(
        &chat.agent_said(r#"{"type":"control_request","request_id":"h1","request":{"subtype":"hook_callback"}}"#),
    );
    assert_eq!(no["response"]["subtype"], "error");
}

#[test]
fn options_go_to_claude_as_control_requests() {
    let mut chat = opened();
    let set = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":5,"method":"session/set_config_option","params":{"configId":"mode","value":"plan"}}"#,
    ));
    assert_eq!(
        set["request"],
        json!({"subtype": "set_permission_mode", "mode": "plan"})
    );
    let answer = to_client(&chat.agent_said(
        &json!({"type": "control_response", "response": {"subtype": "success", "request_id": set["request_id"], "response": {"mode": "plan"}}}).to_string(),
    ));
    let options: Vec<stithy_core::acp::ConfigOption> =
        serde_json::from_value(answer["result"]["configOptions"].clone()).unwrap();
    assert_eq!(
        stithy_core::acp::option_of(&options, "mode").and_then(|o| o.current()),
        Some("plan")
    );

    let set = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":6,"method":"session/set_config_option","params":{"configId":"model","value":"claude-opus-5-5"}}"#,
    ));
    assert_eq!(
        set["request"],
        json!({"subtype": "set_model", "model": "claude-opus-5-5"})
    );
    let set = to_agent(&chat.client_said(
        r#"{"jsonrpc":"2.0","id":7,"method":"session/set_config_option","params":{"configId":"effort","value":"low"}}"#,
    ));
    assert_eq!(
        set["request"],
        json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": "low"}})
    );
    let failed = to_client(&chat.agent_said(
        &json!({"type": "control_response", "response": {"subtype": "error", "request_id": set["request_id"], "error": "nope"}}).to_string(),
    ));
    assert_eq!(
        (failed["id"].as_i64(), failed["error"]["message"].as_str()),
        (Some(7), Some("nope"))
    );
}

#[test]
fn its_own_questions_go_to_the_person_and_the_answers_back_as_its_input() {
    let mut chat = opened();
    chat.client_said(
        r#"{"jsonrpc":"2.0","id":8,"method":"session/prompt","params":{"prompt":[{"type":"text","text":"plan it"}]}}"#,
    );
    let ask = to_client(&chat.agent_said(
        r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which database?","header":"DB","options":[{"label":"Postgres (Recommended)","description":"Robust"},{"label":"SQLite"}],"multiSelect":false},{"question":"Name?","header":"Name","options":[],"multiSelect":false}]},"tool_use_id":"t5"}}"#,
    ));
    let request: stithy_core::acp::PermissionRequest = serde_json::from_value(ask["params"].clone()).unwrap();
    let questions = request.questions().unwrap();
    assert_eq!(
        (
            questions[0].question.as_str(),
            questions[0].recommended,
            questions[0].options[0].label.as_str()
        ),
        ("Which database?", Some(0), "Postgres")
    );
    assert_eq!(request.tool_call.title.as_deref(), Some("Ask 2 questions"));

    // Answered: Claude gets its input back with the answers, by question.
    let allowed = to_agent(&chat.client_said(
        &json!({"jsonrpc": "2.0", "id": ask["id"], "result": stithy_core::acp::answered_outcome("answer", &[Some("Postgres".into()), None])}).to_string(),
    ));
    let decision = &allowed["response"]["response"];
    assert_eq!(decision["behavior"], "allow");
    assert_eq!(
        decision["updatedInput"]["answers"],
        json!({"Which database?": "Postgres"})
    );
    assert_eq!(decision["updatedInput"]["questions"][1]["question"], "Name?");

    // Not answered: Claude goes on without.
    let ask = to_client(&chat.agent_said(
        r#"{"type":"control_request","request_id":"q2","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Sure?","options":[],"multiSelect":false}]},"tool_use_id":"t6"}}"#,
    ));
    let denied = to_agent(&chat.client_said(
        &json!({"jsonrpc": "2.0", "id": ask["id"], "result": {"outcome": {"outcome": "selected", "optionId": "dismiss"}}}).to_string(),
    ));
    assert_eq!(denied["response"]["response"]["behavior"], "deny");
}

#[test]
fn without_a_model_asked_for_and_no_default_it_runs_with_the_first() {
    // As the demo agent answers: one model, no "default".
    let config = ClaudeChatConfig {
        session: SESSION.into(),
        model: None,
        effort: None,
    };
    let mut chat = ClaudeChat::new(&config.to_json()).unwrap();
    chat.client_said(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#);
    let initialize = to_agent(
        &chat.client_said(r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{"cwd":"/w","mcpServers":[]}}"#),
    );
    let answer = to_client(&chat.agent_said(
        &json!({"type": "control_response", "response": {"subtype": "success", "request_id": initialize["request_id"], "response": {
            "models": [{"value": "demo", "displayName": "Demo", "supportedEffortLevels": []}],
            "current_permission_mode": "default",
        }}})
        .to_string(),
    ));
    let result: stithy_core::acp::SessionResponse = serde_json::from_value(answer["result"].clone()).unwrap();
    let model = stithy_core::acp::option_of(&result.config_options, "model").unwrap();
    assert_eq!(model.current(), Some("demo"));
    assert!(!model.has("default"), "no made-up Default beside it");
}
