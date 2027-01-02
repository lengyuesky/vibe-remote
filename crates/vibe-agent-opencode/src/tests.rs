use super::*;

fn client(native: Option<&str>, fork: bool) -> OpenCode {
    OpenCode::new(&Launch {
        program: "opencode".into(),
        cwd: "/repo".into(),
        options: Options::default(),
        native_id: native.map(str::to_owned),
        fork,
        stream: true,
    })
}

fn frame(client: &mut OpenCode, value: Value) -> Result<Output> {
    let mut out = Output::default();
    client.frame(value, &mut out)?;
    Ok(out)
}

fn start(client: &mut OpenCode) -> Result<Value> {
    let out = frame(
        client,
        json!({"id":"init","result":{"protocolVersion":1,"agentCapabilities":{
            "loadSession":true,"sessionCapabilities":{"fork":{}},"promptCapabilities":{"image":true}
        }}}),
    )?;
    Ok(out.frames[0].clone())
}

fn send(client: &mut OpenCode, key: &str) -> Result<Value> {
    let mut out = Output::default();
    client.input(
        Action::Send(
            Input {
                id: key.into(),
                text: "hello".into(),
                attachments: vec![],
            },
            Options::default(),
        ),
        &mut out,
    )?;
    Ok(out.frames[0].clone())
}

fn update(update: Value) -> Value {
    json!({"method":"session/update","params":{"sessionId":"ses_test","update":update}})
}

fn active() -> Result<OpenCode> {
    let mut c = client(None, false);
    assert_eq!(start(&mut c)?["method"], "session/new");
    frame(
        &mut c,
        json!({"id":"open","result":{"sessionId":"ses_test"}}),
    )?;
    assert_eq!(send(&mut c, "turn")?["method"], "session/prompt");
    Ok(c)
}

#[test]
fn no_replay_or_cross_session_writes() -> Result<()> {
    let mut c = client(Some("ses_test"), false);
    assert_eq!(start(&mut c)?["method"], "session/load");
    let chunk = update(json!({"sessionUpdate":"agent_message_chunk","content":{"text":"old"}}));
    assert!(frame(&mut c, chunk.clone())?.events.is_empty());
    let loaded = frame(&mut c, json!({"id":"open","result":{}}))?;
    assert!(matches!(&loaded.events[..],[Event::Ready(s)] if s=="ses_test"));
    send(&mut c, "turn")?;
    let mut foreign = chunk.clone();
    foreign["params"]["sessionId"] = json!("ses_other");
    assert!(frame(&mut c, foreign)?.events.is_empty());
    let first = frame(&mut c, chunk.clone())?;
    let second = frame(&mut c, chunk)?;
    assert!(
        matches!((&first.events[..],&second.events[..]),([Event::Delta{id:a,..}],[Event::Delta{id:b,..}]) if a==b)
    );
    for (fork, returned) in [(false, "ses_other"), (true, "ses_test"), (true, "../bad")] {
        let mut c = client(Some("ses_test"), fork);
        let request = start(&mut c)?;
        assert_eq!(request["params"]["sessionId"], "ses_test");
        assert!(frame(&mut c, json!({"id":"open","result":{"sessionId":returned}})).is_err());
    }
    Ok(())
}

#[test]
fn configure_before_prompt_and_bound_images() -> Result<()> {
    let mut c = client(None, false);
    c.launch.options.model = "local/chat".into();
    c.launch.options.effort = "high".into();
    start(&mut c)?;
    let configured = |key, model, effort| {
        json!({"id":key,"result":{"sessionId":"ses_test","configOptions":[
        {"id":"model","currentValue":model}, {"id":"effort","currentValue":effort,"options":[{"value":"high"}]}]}})
    };
    let open = frame(&mut c, configured("open", "local/old", "default"))?;
    assert_eq!(open.frames[0]["params"]["configId"], "model");
    let changed = frame(&mut c, configured("model", "local/chat", "default"))?;
    assert_eq!(changed.frames[0]["params"]["configId"], "effort");
    assert!(send(&mut c, "premature").is_err());
    let ready = frame(&mut c, configured("effort", "local/chat", "high"))?;
    assert!(matches!(
        &ready.events[..],
        [Event::Model(m), Event::Effort(e), Event::Ready(_)] if m == "local/chat" && e == "high"
    ));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pic.png");
    std::fs::write(&path, [1, 2, 3])?;
    let input = Input {
        id: "media".into(),
        text: "test".into(),
        attachments: vec![path.display().to_string(), "/repo/file.txt".into()],
    };
    let mut out = Output::default();
    c.input(Action::Send(input, Options::default()), &mut out)?;
    let prompt = &out.frames[0]["params"]["prompt"];
    assert!(
        prompt[0]["text"]
            .as_str()
            .unwrap()
            .contains("/repo/file.txt")
    );
    assert_eq!(
        prompt[1],
        json!({"type":"image","data":"AQID","mimeType":"image/png"})
    );
    Ok(())
}

#[test]
fn permissions_are_single_use_and_fail_closed() -> Result<()> {
    let mut c = active()?;
    // 即使 JSON-RPC 两端使用相同的请求编号，也不能误结束本轮。
    let request = json!({"id":"turn","method":"session/request_permission","params":{"sessionId":"ses_test",
        "toolCall":{"toolCallId":"a","title":"edit","content":[{"type":"diff","path":"a.rs","oldText":"before","newText":"after"}]},
        "options":[{"kind":"allow_always","optionId":"all"},{"kind":"allow_once","optionId":"ok"},{"kind":"reject_once","optionId":"no"}]}});
    for (allow, expected) in [(true, "ok"), (false, "no")] {
        let out = frame(&mut c, request.clone())?;
        let [Event::Request(card)] = &out.events[..] else {
            panic!()
        };
        assert!(card.detail.contains("before") && card.detail.contains("after"));
        let mut out = Output::default();
        for _ in 0..2 {
            c.input(
                Action::Answer(Answer {
                    allow,
                    request: card.request.clone(),
                    ..Default::default()
                }),
                &mut out,
            )?;
        }
        assert_eq!(out.frames.len(), 1);
        assert_eq!(out.frames[0]["result"]["outcome"]["optionId"], expected);
    }
    for mut params in [
        json!({"sessionId":"ses_other"}),
        json!({"options":[{"kind":"allow_always","optionId":"all"}]}),
        json!({"toolCall":{"toolCallId":"a","title":"edit","rawInput":{"text":"x".repeat(81*1024)}}}),
    ] {
        let mut invalid = request.clone();
        invalid["params"]
            .as_object_mut()
            .unwrap()
            .append(params.as_object_mut().unwrap());
        let out = frame(&mut c, invalid)?;
        assert_eq!(out.frames[0]["result"]["outcome"]["outcome"], "cancelled");
        assert!(!out.events.iter().any(|e| matches!(e, Event::Request(_))));
    }
    frame(&mut c, request)?;
    let resolved = frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call_update","toolCallId":"a","status":"failed"})),
    )?;
    assert!(
        resolved
            .events
            .iter()
            .any(|e| matches!(e,Event::Resolved(id) if id=="turn"))
    );
    Ok(())
}

#[test]
fn cancellation_waits_for_matching_response_and_errors_stay_local() -> Result<()> {
    let mut c = active()?;
    let mut out = Output::default();
    c.input(Action::Interrupt, &mut out)?;
    assert_eq!(out.frames[0]["method"], "session/cancel");
    assert!(out.frames[0].get("id").is_none() && out.events.is_empty());
    let end = json!({"id":"turn","result":{"stopReason":"cancelled"}});
    assert!(matches!(
        frame(&mut c, end.clone())?.events.last(),
        Some(Event::Finished)
    ));
    send(&mut c, "next")?;
    assert!(frame(&mut c, end)?.events.is_empty());
    let failed = frame(
        &mut c,
        json!({"id":"next","error":{"message":"private details"}}),
    )?;
    assert!(matches!(&failed.events[..],[Event::Failed(s)] if !s.contains("private details")));
    Ok(())
}

#[test]
fn options_reject_foreign_permissions_and_invalid_models() {
    for model in ["--help", "no-provider", "/empty", "a/", "a/b\nc", "a/b#xhigh"] {
        assert!(
            Options {
                model: model.into(),
                ..Default::default()
            }
            .validate("opencode")
            .is_err()
        );
    }
    assert!(
        Options {
            permission: "acceptEdits".into(),
            ..Default::default()
        }
        .validate("opencode")
        .is_err()
    );
    assert!(
        Options {
            model: "provider/org/name".into(),
            effort: "high".into(),
            ..Default::default()
        }
        .validate("opencode")
        .is_ok()
    );
}

#[test]
fn assistant_steps_group_parallel_tools_and_advance_after_completion() -> Result<()> {
    let mut c = active()?;
    let thought1 = frame(
        &mut c,
        update(json!({"sessionUpdate":"agent_thought_chunk","content":{"text":"先读文件"}})),
    )?;
    let tool1 = frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call","toolCallId":"t1","title":"read A"})),
    )?;
    let tool2 = frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call","toolCallId":"t2","title":"read B"})),
    )?;
    frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed"})),
    )?;
    frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call_update","toolCallId":"t2","status":"completed"})),
    )?;
    let tool3 = frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call","toolCallId":"t3","title":"edit A"})),
    )?;
    frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call_update","toolCallId":"t3","status":"completed"})),
    )?;
    let reply = frame(
        &mut c,
        update(json!({"sessionUpdate":"agent_message_chunk","content":{"text":"已完成"}})),
    )?;
    let step = |out: &Output| match &out.events[0] {
        Event::Delta { assistant_turn, .. } => assistant_turn.clone().unwrap(),
        Event::Message(m) => m.assistant_turn.clone().unwrap(),
        _ => panic!("unexpected event"),
    };
    let s1 = step(&thought1);
    assert_eq!(s1, step(&tool1));
    assert_eq!(s1, step(&tool2));
    let s2 = step(&tool3);
    assert_ne!(s1, s2);
    let s3 = step(&reply);
    assert_ne!(s2, s3);

    // 同一助手回复的思考块（带 :reasoning:0 后缀）与正文块共享同一 assistant_turn，
    // 已结束工具的延迟更新不新增消息也不多计轮数。
    let t_chunk = frame(
        &mut c,
        update(json!({"sessionUpdate":"agent_thought_chunk","messageId":"msg_1:reasoning:0","content":{"text":"思考"}})),
    )?;
    let a_chunk = frame(
        &mut c,
        update(json!({"sessionUpdate":"agent_message_chunk","messageId":"msg_1","content":{"text":"答复"}})),
    )?;
    assert_eq!(step(&t_chunk), "msg_1");
    assert_eq!(step(&a_chunk), "msg_1");
    let late = frame(
        &mut c,
        update(json!({"sessionUpdate":"tool_call_update","toolCallId":"t3","status":"completed","title":"edit A"})),
    )?;
    assert_eq!(step(&late), s2);
    Ok(())
}

#[test]
fn normalizes_model_variant_suffix_and_reports_token_speed() -> Result<()> {
    let mut c = OpenCode::new(&Launch {
        program: "opencode".into(),
        cwd: "/repo".into(),
        options: Options {
            model: "magpie/pirten/gemini-4-neon-high#xhigh".into(),
            ..Default::default()
        },
        native_id: None,
        fork: false,
        stream: true,
    });
    assert_eq!(c.launch.options.model, "magpie/pirten/gemini-4-neon-high");
    assert_eq!(c.launch.options.effort, "xhigh");
    start(&mut c)?;
    let open = frame(
        &mut c,
        json!({"id":"open","result":{"sessionId":"ses_test","configOptions":[
            {"id":"model","currentValue":"magpie/pirten/gemini-4-neon-high#xhigh","options":[
                {"value":"magpie/pirten/gemini-4-neon-high#xhigh"},
                {"value":"magpie/pirten/gemini-4-neon-high"}
            ]},
            {"id":"effort","currentValue":"xhigh","options":[{"value":"high"},{"value":"xhigh"}]}
        ]}}),
    )?;
    assert!(open.events.iter().any(|e| matches!(
        e,
        Event::Features("models", list) if list == &vec!["magpie/pirten/gemini-4-neon-high".to_owned()]
    )));
    assert!(open.events.iter().any(|e| matches!(
        e,
        Event::Model(m) if m == "magpie/pirten/gemini-4-neon-high"
    )));
    assert!(open.events.iter().any(|e| matches!(
        e,
        Event::Effort(level) if level == "xhigh"
    )));
    send(&mut c, "turn")?;
    std::thread::sleep(std::time::Duration::from_millis(65));
    let done = frame(
        &mut c,
        json!({"id":"turn","result":{"stopReason":"end_turn","usage":{"inputTokens":120,"outputTokens":30,"totalTokens":150}}}),
    )?;
    let usage = done
        .events
        .iter()
        .find_map(|e| match e {
            Event::Usage(v) => Some(v),
            _ => None,
        })
        .unwrap();
    assert!(usage["speed"].as_f64().is_some_and(|s| s > 0.0));
    Ok(())
}
