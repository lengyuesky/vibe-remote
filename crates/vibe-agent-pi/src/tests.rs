use super::*;

fn adapter(native: Option<&str>, fork: bool) -> Pi {
    Pi::new(&Launch {
        program: "pi".into(),
        cwd: ".".into(),
        options: Options::default(),
        native_id: native.map(str::to_owned),
        fork,
        stream: true,
    })
}

fn state(request: &str, sid: &str) -> Value {
    json!({"type":"response","id":request,"command":"get_state","success":true,
        "data":{"sessionId":sid,"model":{"id":"demo","provider":"fixture","contextWindow":2048}}})
}

fn start_turn() -> Result<Pi> {
    let mut pi = adapter(None, false);
    let mut out = Output::default();
    pi.frame(state("init", "local"), &mut out)?;
    assert!(matches!(
        out.events.as_slice(),
        [Event::Model(m), Event::ReadyWithoutSession] if m == "fixture/demo"
    ));
    assert_eq!(out.frames[0]["type"], "get_commands");
    let input = Input {
        id: "turn".into(),
        text: "hello".into(),
        attachments: vec![],
    };
    pi.input(Action::Send(input, Options::default()), &mut out)?;
    Ok(pi)
}

#[test]
fn launch_uses_only_supported_options_and_encodes_attachments() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let options = Options {
        model: "one/demo".into(),
        effort: "off".into(),
        ..Default::default()
    };
    assert_eq!(
        args(dir.path(), &options, None, false)?,
        ["--model", "one/demo", "--thinking", "off"]
    );
    assert!(args(dir.path(), &options, None, true).is_err());
    for bad in [
        json!({"permission":"manual"}),
        json!({"sandbox":"read-only"}),
        json!({"model":"--fork"}),
        json!({"effort":"ultra"}),
    ] {
        assert!(args(dir.path(), &serde_json::from_value(bad)?, None, false).is_err());
    }
    let file = dir.path().join("测试.PNG");
    std::fs::write(&file, [1, 2, 3])?;
    let frame = prompt(Input {
        id: "turn".into(),
        text: "查看文件".into(),
        attachments: vec![file.display().to_string(), "notes.txt".into()],
    })?;
    assert_eq!(
        frame,
        json!({"type":"prompt","id":"turn","message":"查看文件\n附件路径：notes.txt",
        "images":[{"type":"image","data":"AQID","mimeType":"image/png"}]})
    );
    Ok(())
}

#[test]
fn checks_session_identity_for_resume_fork_and_extension_commands() -> Result<()> {
    for (fork, sid, valid) in [
        (false, "a", true),
        (false, "ab", false),
        (true, "a", false),
        (true, "b", true),
    ] {
        let mut pi = adapter(Some("a"), fork);
        let mut out = Output::default();
        assert_eq!(pi.frame(state("init", sid), &mut out).is_ok(), valid);
        if valid {
            assert!(matches!(
                &out.events[..],
                [Event::Model(m), Event::Ready(value)] if m == "fixture/demo" && value == sid
            ));
        } else {
            assert!(out.events.is_empty());
        }
    }
    let mut pi = start_turn()?;
    let mut out = Output::default();
    pi.frame(
        json!({"type":"response","id":"turn","command":"prompt","success":true,
        "data":{"disposition":"handled"}}),
        &mut out,
    )?;
    assert!(out.events.is_empty());
    assert_eq!(out.frames[0]["type"], "get_state");
    let check = str_at(&out.frames[0], "id").to_owned();
    assert!(pi.frame(state(&check, "other"), &mut out).is_err());
    assert!(out.events.is_empty());
    Ok(())
}

#[test]
fn extension_started_run_and_late_checks_do_not_end_another_turn() -> Result<()> {
    let mut pi = start_turn()?;
    let mut out = Output::default();
    pi.frame(
        json!({"type":"response","command":"prompt","id":"turn","success":true,
        "data":{"disposition":"handled"}}),
        &mut out,
    )?;
    let mut busy = state(str_at(&out.frames[0], "id"), "local");
    busy["data"]["isStreaming"] = true.into();
    pi.frame(busy, &mut out)?;
    assert!(out.events.is_empty());
    pi.frame(json!({"type":"agent_settled"}), &mut out)?;
    assert!(matches!(&out.events[..], [Event::Finished]));
    out.events.clear();
    pi.input(
        Action::Send(
            Input {
                id: "next".into(),
                text: "下一轮".into(),
                attachments: vec![],
            },
            Options::default(),
        ),
        &mut out,
    )?;
    pi.frame(state("turn", "local"), &mut out)?;
    assert!(out.events.is_empty());
    assert_eq!(pi.pending.as_deref(), Some("next"));
    Ok(())
}

#[test]
fn streams_only_visible_content_and_waits_for_settled_after_retry() -> Result<()> {
    let mut pi = start_turn()?;
    let mut out = Output::default();
    for frame in [
        json!({"type":"message_end","message":{"role":"user"}}),
        json!({"type":"message_end","message":{"role":"assistant","stopReason":"error","errorMessage":"private"}}),
        json!({"type":"agent_end","willRetry":true}),
        json!({"type":"auto_retry_start"}),
        json!({"type":"message_update","assistantMessageEvent":{"type":"thinking_delta","delta":"private"}}),
        json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"回"}}),
        json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop",
            "content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"回复"}],
            "usage":{"input":10,"cacheRead":5,"cacheWrite":3,"output":2}}}),
        json!({"type":"agent_end"}),
    ] {
        pi.frame(frame, &mut out)?;
    }
    let [
        Event::Ready(native),
        Event::Message(retry),
        Event::Delta { id, text, .. },
        Event::Message(msg),
        Event::Usage(usage),
    ] = &out.events[..]
    else {
        panic!("回复或重试事件顺序错误")
    };
    assert_eq!(native, "local");
    assert_eq!(retry.role, "system");
    assert_eq!(text, "回");
    assert_eq!(id, &msg.id);
    assert_eq!(msg.text, "回复");
    assert_eq!(
        usage,
        &json!({"input":18,"output":2,"total":20,"context":2048})
    );
    out.events.clear();
    for _ in 0..2 {
        pi.frame(json!({"type":"agent_settled"}), &mut out)?;
    }
    assert!(matches!(out.events.as_slice(), [Event::Finished]));
    Ok(())
}

#[test]
fn consecutive_tool_updates_replace_one_message_without_private_metadata() -> Result<()> {
    let mut pi = start_turn()?;
    let mut out = Output::default();
    for frame in [
        json!({"type":"tool_execution_start","toolCallId":"a","toolName":"read","args":{"file":"private"}}),
        json!({"type":"tool_execution_update","toolCallId":"a","toolName":"read","partialResult":{"content":"进度"}}),
        json!({"type":"tool_execution_end","toolCallId":"a","toolName":"read",
               "result":{"content":[{"type":"text","text":"正文"}],"details":"private"},"isError":false}),
        json!({"type":"message_end","message":{"role":"toolResult","content":"重复结果"}}),
    ] {
        pi.frame(frame, &mut out)?;
    }
    let [
        Event::Message(start),
        Event::Message(part),
        Event::Message(end),
    ] = &out.events[..]
    else {
        panic!("工具结果与进度应依次更新")
    };
    assert_eq!(start.id, part.id);
    assert_eq!(part.id, end.id);
    assert_eq!(part.text, "进度");
    assert_eq!(end.text, "正文");
    assert_eq!(end.title.as_deref(), Some("工具结果 · read"));
    Ok(())
}

#[test]
fn rejection_abort_and_compaction_each_complete_only_their_own_action() -> Result<()> {
    let mut pi = start_turn()?;
    let mut out = Output::default();
    pi.frame(
        json!({"type":"response","command":"prompt","id":"turn","success":false,"error":"private"}),
        &mut out,
    )?;
    assert!(matches!(&out.events[..], [Event::Failed(msg)] if !msg.contains("private")));
    assert!(!pi.persisted);
    out.events.clear();
    pi.input(Action::Compact, &mut out)?;
    pi.frame(json!({"type":"agent_settled"}), &mut out)?;
    assert!(out.events.is_empty());
    let request = out.frames.pop().unwrap();
    assert_eq!(request["type"], "compact");
    pi.frame(
        json!({"type":"response","id":request["id"],"command":"compact","success":true}),
        &mut out,
    )?;
    assert!(matches!(
        &out.events[..],
        [Event::Message(_), Event::Finished]
    ));
    let mut pi = start_turn()?;
    out.events.clear();
    pi.input(Action::Interrupt, &mut out)?;
    assert_eq!(out.frames[0]["type"], "abort");
    pi.frame(json!({"type":"agent_settled","aborted":true}), &mut out)?;
    assert!(
        matches!(&out.events[..], [Event::Message(msg),Event::Finished] if msg.text.contains("已停止"))
    );
    Ok(())
}

#[test]
fn extension_questions_keep_native_ids_local_and_have_a_cancel_path() -> Result<()> {
    let mut pi = start_turn()?;
    let mut out = Output::default();
    let request = json!({"type":"extension_ui_request","id":"native-id","method":"select",
        "title":"请选择","options":["甲","乙"]});
    pi.frame(request.clone(), &mut out)?;
    let Event::Request(approval) = out.events.pop().unwrap() else {
        panic!()
    };
    assert!(!serde_json::to_string(&approval)?.contains("native-id"));
    let reply = Answer {
        request: approval.request,
        allow: true,
        answers: [("value".into(), vec!["乙".into()])].into(),
    };
    pi.input(Action::Answer(reply), &mut out)?;
    assert_eq!(
        out.frames[0],
        json!({"type":"extension_ui_response","id":"native-id","value":"乙"})
    );
    pi.frame(json!({"type":"extension_ui_request","id":"bad","method":"select","title":"空","options":[]}), &mut out)?;
    assert_eq!(
        out.frames[1],
        json!({"type":"extension_ui_response","id":"bad","cancelled":true})
    );
    assert!(adapter(None, false).frame(request, &mut out).is_err());
    Ok(())
}

#[test]
fn emits_thinking_level_from_state_when_supported() -> Result<()> {
    let mut pi = adapter(None, false);
    let mut out = Output::default();
    let mut frame = state("init", "local");
    frame["data"]["thinkingLevel"] = json!("high");
    pi.frame(frame, &mut out)?;
    assert!(matches!(
        out.events.as_slice(),
        [Event::Model(m), Event::Effort(e), Event::ReadyWithoutSession]
            if m == "fixture/demo" && e == "high"
    ));
    Ok(())
}

#[test]
fn reports_token_speed_for_assistant_message() -> Result<()> {
    let mut pi = start_turn()?;
    let mut out = Output::default();
    pi.frame(
        json!({"type":"message_start","message":{"role":"assistant"}}),
        &mut out,
    )?;
    std::thread::sleep(std::time::Duration::from_millis(65));
    pi.frame(
        json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop",
            "content":[{"type":"text","text":"完成"}],
            "usage":{"input":100,"output":20,"totalTokens":120}}}),
        &mut out,
    )?;
    let usage = out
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
