use anyhow::Result;
use serde_json::json;
use vibe_agent_api::{Action, Adapter, Event, Input, Launch, Options, Output};
use vibe_agent_codex::Codex;

fn adapter() -> Codex {
    Codex::new(Launch {
        program: "codex".into(),
        cwd: ".".into(),
        options: Default::default(),
        native_id: None,
        fork: false,
        stream: true,
    })
}

#[test]
fn patch_is_correlated_and_late_details_replace_the_same_approval() -> Result<()> {
    let mut codex = adapter();
    let mut out = Output::default();
    let params = json!({"threadId":"thread","turnId":"turn","itemId":"exec-1"});
    let mut patch = params.clone();
    patch["changes"] = json!([{"path":"a.txt","kind":{"type":"add"},"diff":"+新增内容"}]);
    let mut unrelated = patch.clone();
    unrelated["turnId"] = json!("other");
    codex.frame(
        json!({"method":"item/fileChange/patchUpdated","params":unrelated}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/fileChange/requestApproval","id":12,"params":params}),
        &mut out,
    )?;
    let Some(Event::Request(early)) = out.events.pop() else {
        panic!("缺少原始审批")
    };
    assert!(!early.detail.contains("a.txt") && early.detail.contains("尚未提供"));
    codex.frame(
        json!({"method":"item/fileChange/patchUpdated","params":patch}),
        &mut out,
    )?;
    assert!(out.events.iter().any(|event|matches!(event,Event::Request(a) if a.id==early.id && a.detail.contains("新建 a.txt\n+新增内容"))));
    out.events.clear();
    codex.frame(
        json!({"method":"serverRequest/resolved","params":{"requestId":12}}),
        &mut out,
    )?;
    patch["changes"][0]["diff"] = json!("+新内容");
    codex.frame(
        json!({"method":"item/fileChange/patchUpdated","params":patch}),
        &mut out,
    )?;
    assert!(!out.events.iter().any(|e| matches!(e, Event::Request(_))));
    Ok(())
}

#[test]
fn failed_tool_is_identifiable_without_reading_its_output() -> Result<()> {
    let mut codex = adapter();
    let mut out = Output::default();
    let item = json!({"id":"one","type":"mcpToolCall","server":"local","tool":"test","error":{"message":"not found"}});
    codex.frame(
        json!({"method":"item/completed","params":{"item":item}}),
        &mut out,
    )?;
    assert!(
        matches!(&out.events[..], [Event::Message(m)] if m.title.as_deref() == Some("工具失败 · local · test") && m.text.contains("not found"))
    );
    Ok(())
}

#[test]
fn command_context_and_background_child_lifetime() -> Result<()> {
    let mut codex = adapter();
    let mut out = Output::default();
    let command = json!({"id":"item","type":"commandExecution","cwd":"/project","command":"pwd"});
    codex.frame(
        json!({"method":"item/started","params":{"threadId":"t","turnId":"r","item":command}}),
        &mut out,
    )?;
    codex.frame(json!({"method":"item/commandExecution/requestApproval","id":1,"params":{"threadId":"t","turnId":"r","itemId":"item"}}),&mut out)?;
    assert!(
        matches!(out.events.pop(),Some(Event::Request(a)) if a.detail.contains("$ pwd") && a.detail.contains("/project"))
    );
    for (status, active) in [("running", true), ("completed", false)] {
        out.events.clear();
        let task = json!({"id":"tool","type":"collabAgentToolCall","status":"completed","receiverThreadIds":["sub"],"agentsStates":{"sub":{"status":status}}});
        codex.frame(
            json!({"method":"item/completed","params":{"threadId":"t","turnId":"r","item":task}}),
            &mut out,
        )?;
        assert!(out.events.iter().any(|e|matches!(e,Event::Background(name,running) if name=="thread-sub" && *running==active)));
    }
    Ok(())
}

#[test]
fn each_turn_uses_current_options_on_the_same_thread() -> Result<()> {
    let mut codex = adapter();
    codex.frame(
        json!({"id":"open","result":{"thread":{"id":"thread"}}}),
        &mut Output::default(),
    )?;
    for (id, model, effort) in [("one", "local", "low"), ("two", "other", "high")] {
        let mut out = Output::default();
        let input = Input {
            id: id.into(),
            text: "hello".into(),
            attachments: vec![],
        };
        let options = Options {
            model: model.into(),
            effort: effort.into(),
            ..Default::default()
        };
        codex.input(Action::Send(input, options), &mut out)?;
        assert_eq!(out.frames.len(), 1);
        assert_eq!(out.frames[0]["method"], "turn/start");
        let params = &out.frames[0]["params"];
        assert_eq!(params["threadId"], "thread");
        assert_eq!(params["model"], model);
        assert_eq!(params["effort"], effort);
        codex.frame(
            json!({"method":"turn/completed","params":{"turn":{"id":id,"status":"completed"}}}),
            &mut out,
        )?;
    }
    Ok(())
}

#[test]
fn rollback_checks_the_native_boundary_before_reverting() -> Result<()> {
    use vibe_agent_api::Revert;
    let mut codex = adapter();
    for (target, accepted) in [("newer", false), ("first", true)] {
        let mut out = Output::default();
        codex.input(
            Action::Revert(Revert {
                turns: 2,
                turn_id: Some("first".into()),
            }),
            &mut out,
        )?;
        assert_eq!(out.frames[0]["params"]["limit"], 2);
        codex.frame(
            json!({"id":"listRevert", "result":{"data":[{"id":"last"},{"id":target}]}}),
            &mut out,
        )?;
        if !accepted {
            assert_eq!(out.frames.len(), 1);
            assert!(matches!(&out.events[..], [Event::Failed(_)]));
            continue;
        }
        assert_eq!(out.frames[1]["method"], "thread/revert");
        assert_eq!(out.frames[1]["params"]["beforeTurnId"], "first");
        assert!(out.events.is_empty());
        codex.frame(json!({"id":"revert","result":{}}), &mut out)?;
        assert!(
            matches!(&out.events[..], [Event::Reverted(r), Event::Finished] if r.turns == 2 && r.turn_id.as_deref() == Some("first"))
        );
    }
    Ok(())
}

#[test]
fn quick_stop_only_targets_the_starting_turn() -> Result<()> {
    let mut codex = adapter();
    let mut out = Output::default();
    codex.input(
        Action::Send(
            Input {
                id: "q".into(),
                text: "hello".into(),
                attachments: vec![],
            },
            Default::default(),
        ),
        &mut out,
    )?;
    codex.input(Action::Interrupt, &mut out)?;
    for turn in ["t1", "t2"] {
        let params = json!({"turn":{"id":turn,"status":"completed"}});
        codex.frame(json!({"method":"turn/started","params":params}), &mut out)?;
        codex.frame(json!({"method":"turn/completed","params":params}), &mut out)?;
        codex.frame(json!({"id":"turn","result":params}), &mut out)?;
    }
    assert_eq!(out.frames.len(), 2);
    assert_eq!(out.frames[1]["method"], "turn/interrupt");
    assert_eq!(out.frames[1]["params"]["turnId"], "t1");
    let starts = out
        .events
        .iter()
        .filter_map(|event| match event {
            Event::TurnStarted {
                message_id,
                turn_id,
            } => Some((message_id.as_str(), turn_id.as_str())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(starts, [("q", "t1")]);
    Ok(())
}

#[test]
fn reports_active_model_and_effort_without_overwriting_open_model() -> Result<()> {
    let mut codex = adapter();
    let mut out = Output::default();
    codex.frame(
        json!({"id":"open","result":{"thread":{"id":"thread","model":"custom-model"}}}),
        &mut out,
    )?;
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::Model(m) if m == "custom-model"))
    );
    out.events.clear();
    codex.frame(
        json!({"id":"models","result":{"data":[
            {"model":"other-default","isDefault":true,"defaultReasoningEffort":"low"},
            {"model":"custom-model","defaultReasoningEffort":"high"}
        ]}}),
        &mut out,
    )?;
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, Event::Model(m) if m == "other-default"))
    );
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, Event::Effort(e) if e == "high"))
    );
    Ok(())
}

#[test]
fn groups_parallel_codex_tools_and_counts_consecutive_tool_steps() -> Result<()> {
    let mut codex = adapter();
    let mut out = Output::default();
    codex.frame(
        json!({"method":"turn/started","params":{"turn":{"id":"turn-1"}}}),
        &mut out,
    )?;
    // 第 1 步：思考 + 并行两个命令
    codex.frame(
        json!({"method":"item/reasoning/summaryTextDelta","params":{"itemId":"r1","delta":"先检查"}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/started","params":{"item":{"id":"c1","type":"commandExecution","command":"ls","status":"inProgress"}}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/started","params":{"item":{"id":"c2","type":"commandExecution","command":"pwd","status":"inProgress"}}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/completed","params":{"item":{"id":"c1","type":"commandExecution","command":"ls","status":"completed"}}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/completed","params":{"item":{"id":"c2","type":"commandExecution","command":"pwd","status":"completed"}}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"total":{"inputTokens":10,"outputTokens":5,"totalTokens":15}}}}),
        &mut out,
    )?;
    // 第 2 步：无思考，直接执行下一条命令
    codex.frame(
        json!({"method":"item/started","params":{"item":{"id":"c3","type":"commandExecution","command":"cat a","status":"inProgress"}}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/completed","params":{"item":{"id":"c3","type":"commandExecution","command":"cat a","status":"completed"}}}),
        &mut out,
    )?;
    // 第 3 步：连续多段思考 + 最终回复合并为同一步
    codex.frame(
        json!({"method":"item/reasoning/summaryTextDelta","params":{"itemId":"r2","delta":"整理答复"}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/reasoning/summaryTextDelta","params":{"itemId":"r3","delta":"继续整理"}}),
        &mut out,
    )?;
    codex.frame(
        json!({"method":"item/agentMessage/delta","params":{"itemId":"a1","delta":"完成"}}),
        &mut out,
    )?;
    let mut by_id = std::collections::HashMap::new();
    for event in &out.events {
        match event {
            Event::Delta { id, assistant_turn, .. } => {
                by_id.insert(id.clone(), assistant_turn.clone().unwrap());
            }
            Event::Message(m) => {
                by_id.insert(m.id.clone(), m.assistant_turn.clone().unwrap());
            }
            _ => {}
        }
    }
    assert_eq!(by_id["r1"], by_id["c1"]);
    assert_eq!(by_id["r1"], by_id["c2"]);
    assert_ne!(by_id["r1"], by_id["c3"]);
    assert_ne!(by_id["c3"], by_id["r2"]);
    assert_eq!(by_id["r2"], by_id["r3"]);
    assert_eq!(by_id["r2"], by_id["a1"]);
    Ok(())
}
