use super::*;

/// Columns with their stages, and buttons with where they lead, sorted.
fn shape(wf: &Workflow) -> Vec<String> {
    let mut out: Vec<String> = wf
        .states
        .iter()
        .map(|s| {
            let stages: Vec<_> = s.stages.iter().map(|x| x.id.as_str()).collect();
            format!("state {} {} {stages:?}", s.id, s.name)
        })
        .collect();
    let mut buttons: Vec<String> = wf
        .nodes
        .iter()
        .filter(|n| matches!(n.step, Step::Button { .. }))
        .map(|n| {
            let to = wf.chain(&n.id).last().map_or("-".into(), |c| match &c.step {
                Step::MoveTo { to, .. } => format!("move {to}"),
                Step::SetStage { stage } => format!("stage {stage}"),
                s => s.describe().to_owned(),
            });
            format!("{}{:?} {:?} -> {to}", n.state, n.stages, n.label)
        })
        .collect();
    buttons.sort();
    out.extend(buttons);
    out
}

fn pr_block() -> BlockFragment {
    let (frag, issues) = Workflow::pull_request_flow()
        .extract_block("pull_request", "pull_request")
        .unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    frag
}

#[test]
fn a_column_cut_out_goes_in_like_the_built_in_block() {
    let frag = pr_block();
    assert_eq!(frag.builder_role.as_deref(), Some("builder"));
    // What Building does when the comments come back travels with it.
    let carried: Vec<_> = frag
        .nodes
        .iter()
        .filter(|n| n.state == BACK)
        .map(|n| n.id.as_str())
        .collect();
    assert!(carried.contains(&"address_comments"), "{carried:?}");
    assert_eq!(
        frag.nodes.iter().find(|n| n.id == "commit").unwrap().step,
        Step::Entered {
            from: vec![PREV.into()]
        }
    );

    let wf = Workflow::plan_build_review();
    let (r, place) = wf.insert_block(&frag, "code_review", None).unwrap();
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    assert_eq!(r.back_to.as_deref(), Some("building"));
    assert_eq!(place.next.as_deref(), Some("done"));
    assert_eq!(place.states["pull_request"], "pull_request");
    let built_in = wf
        .add_block(Block::PullRequest, &Placement::After("code_review".into()), None)
        .unwrap()
        .workflow;
    assert_eq!(shape(&r.workflow), shape(&built_in));
    // The comments go to the builder there.
    let address = r.workflow.node(&place.nodes["address_comments"]).unwrap();
    assert_eq!(address.state, "building");

    // A second time: fresh ids.
    let (again, place2) = r.workflow.insert_block(&frag, "pull_request", None).unwrap();
    assert_eq!(place2.states["pull_request"], "pull_request_2");
    again.workflow.validate().unwrap();
}

#[test]
fn what_stays_behind_is_said_when_saving() {
    let mut wf = Workflow::plan_build_review();
    // Backlog reacts to Code review, and Code review can send work back to Planning.
    wf.on_entry(
        "backlog",
        "watch",
        &["code_review"],
        vec![Step::StopSessions { role: None }],
    );
    wf.button(
        "code_review",
        "replan_all",
        "Plan again",
        None,
        PressedBy::People,
        "planning",
    );
    wf.validate().unwrap();
    let (frag, issues) = wf.extract_block("code_review", "code_review").unwrap();
    // Shown after the column's name: "Backlog: reacts to tasks from Code review…".
    let texts: Vec<String> = issues.iter().map(|i| format!("{}: {}", i.state, i.text)).collect();
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("backlog: reacts to tasks from Code review")),
        "{texts:#?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("code_review: moves tasks on to Planning")),
        "{texts:#?}"
    );
    let unique: std::collections::BTreeSet<&String> = texts.iter().collect();
    assert_eq!(unique.len(), texts.len(), "{texts:#?}");
    let replan = frag
        .nodes
        .iter()
        .find(|n| matches!(&n.step, Step::MoveTo { to, .. } if to.starts_with(COL)))
        .unwrap();
    assert_eq!(
        replan.step,
        Step::MoveTo {
            to: "$col:planning".into(),
            stage: None,
        }
    );

    // Into a workflow without Planning: it goes to the column after, and says so.
    let (r, _) = Workflow::build_review().insert_block(&frag, "review", None).unwrap();
    assert!(
        r.issues.iter().any(|i| i.text.contains("doesn't have")),
        "{:?}",
        r.issues
    );

    assert!(
        wf.extract_block("backlog", "planning")
            .unwrap_err()
            .0
            .contains("after a column")
    );
    assert!(
        wf.extract_block("done", "building")
            .unwrap_err()
            .0
            .contains("comes before")
    );
}

#[test]
fn merging_takes_theirs_keeps_yours_and_says_where_both_changed() {
    let base = Workflow::plan_build_review();
    let label = |wf: &mut Workflow, id: &str, l: &str| {
        wf.nodes.iter_mut().find(|n| n.id == id).unwrap().label = Some(l.into());
    };
    let mut theirs = base.clone();
    label(&mut theirs, "approve", "Looks good");
    theirs.states[1].name = "Thinking".into();
    // They drop the revision chain.
    let replan: Vec<String> = std::iter::once("replan".to_owned())
        .chain(theirs.chain("replan").iter().map(|n| n.id.clone()))
        .collect();
    theirs.nodes.retain(|n| !replan.contains(&n.id));
    theirs.edges.retain(|e| !replan.contains(&e.from));
    let mut ours = base.clone();
    label(&mut ours, "accept", "Ship it");
    for n in &mut ours.nodes {
        n.y += 7.0; // arranged differently
    }

    let (merged, issues) = ours.merge3(&base, &theirs, "Team flow").unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(merged.node("approve").unwrap().label.as_deref(), Some("Looks good"));
    assert_eq!(merged.node("accept").unwrap().label.as_deref(), Some("Ship it"));
    assert_eq!(merged.states[1].name, "Thinking");
    assert!(merged.node("replan").is_none());
    // Where you put the nodes stays.
    assert_eq!(merged.node("approve").unwrap().y, ours.node("approve").unwrap().y);

    label(&mut ours, "approve", "Approved by me");
    let (merged, issues) = ours.merge3(&base, &theirs, "Team flow").unwrap();
    assert_eq!(merged.node("approve").unwrap().label.as_deref(), Some("Approved by me"));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].node.as_deref(), Some("approve"));
    assert!(issues[0].text.starts_with("Team flow changed this node too"));
}

#[test]
fn an_added_block_updates_and_keeps_your_changes() {
    let v1 = pr_block();
    let (r, place) = Workflow::plan_build_review()
        .insert_block(&v1, "code_review", None)
        .unwrap();
    let mut ours = r.workflow;
    let reply = place.nodes["reply_only"].clone();
    ours.nodes.iter_mut().find(|n| n.id == reply).unwrap().label = Some("Just reply".into());

    // v2: Push is renamed, and a Close button moves tasks on.
    let mut v2 = v1.clone();
    v2.nodes.iter_mut().find(|n| n.id == "push").unwrap().label = Some("Push it".into());
    v2.nodes.push(Node {
        id: "close".into(),
        state: "pull_request".into(),
        label: Some("Close".into()),
        x: 0.0,
        y: 900.0,
        stages: Vec::new(),
        step: Step::Button {
            input: None,
            by: PressedBy::People,
        },
    });
    v2.nodes.push(Node {
        id: "close_1".into(),
        state: "pull_request".into(),
        label: None,
        x: 260.0,
        y: 900.0,
        stages: Vec::new(),
        step: Step::MoveTo {
            to: NEXT.into(),
            stage: None,
        },
    });
    v2.edges.push(Edge::then("close", "close_1"));

    let (updated, issues, place2) = ours.update_block(&place, &v1, &v2, "PR block").unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(
        updated.node(&place.nodes["push"]).unwrap().label.as_deref(),
        Some("Push it")
    );
    assert_eq!(updated.node(&reply).unwrap().label.as_deref(), Some("Just reply"));
    let close = &place2.nodes["close"];
    assert_eq!(updated.moves_of(close), ["done"]);
    // The wiring around it is as it was.
    assert_eq!(updated.moves_of("accept"), ["pull_request"]);

    // v3 renames your reply button too: yours stays, and that's said.
    let mut v3 = v2.clone();
    v3.nodes.iter_mut().find(|n| n.id == "reply_only").unwrap().label = Some("Reply".into());
    let (updated, issues, _) = updated.update_block(&place2, &v2, &v3, "PR block").unwrap();
    assert_eq!(updated.node(&reply).unwrap().label.as_deref(), Some("Just reply"));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].node.as_deref(), Some(reply.as_str()));
}

#[test]
fn origins_roundtrip() {
    let mut wf = Workflow::simple();
    wf.origins = vec![
        Origin::Workflow {
            id: "t1".into(),
            name: "Team".into(),
            version: 2,
        },
        Origin::Block {
            id: "b1".into(),
            name: "PR".into(),
            version: 1,
            place: Placed {
                after: "review".into(),
                ..Placed::default()
            },
        },
    ];
    let back: Workflow = serde_json::from_str(&serde_json::to_string(&wf).unwrap()).unwrap();
    assert_eq!(back, wf);
    assert!(!serde_json::to_string(&Workflow::simple()).unwrap().contains("origins"));
}
