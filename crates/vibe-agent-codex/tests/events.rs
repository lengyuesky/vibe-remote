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
    Ok(())
}
