use super::*;

/// Columns, stages and buttons (with where they lead), buttons sorted.
fn layout(wf: &Workflow) -> String {
    let mut out = vec![format!("# {}", wf.name)];
    for s in &wf.states {
        let stages: Vec<_> = s.stages.iter().map(|x| x.id.as_str()).collect();
        out.push(format!("state {} {} [{}]", s.id, s.name, stages.join(", ")));
    }
    let mut buttons: Vec<String> = wf
        .nodes
        .iter()
        .filter(|n| matches!(n.step, Step::Button { .. }))
        .map(|n| {
            let last = wf.chain(&n.id).last().map_or("-".into(), |c| match &c.step {
                Step::MoveTo { to, .. } => format!("move {to}"),
                Step::SetStage { stage } => format!("stage {stage}"),
                s => s.describe().to_owned(),
            });
            format!(
                "{}[{}] {} \"{}\" -> {last}",
                n.state,
                n.stages.join(", "),
                n.id,
                n.label.as_deref().unwrap_or_default()
            )
        })
        .collect();
    buttons.sort();
    out.extend(buttons);
    out.join("\n")
}

/// What these workflows looked like before they were built from blocks.
const PRESETS: &str = r#"# Plan → Build → Review
state backlog Backlog []
state planning Planning []
state plan_review Plan review []
state building Building []
state code_review Code review []
state done Done []
backlog[] start "Start planning" -> move planning
code_review[] accept "Accept" -> move done
code_review[] rework "Request changes" -> move building
plan_review[] approve "Approve plan" -> move building
plan_review[] revise_plan "Request changes" -> move planning
# Build ⇄ Review
state backlog Backlog []
state building Building []
state review Review [ai, yours]
state done Done []
backlog[] start "Start" -> move building
review[ai] approve "Approve" -> stage yours
review[ai] request_changes "Request changes" -> move building
review[yours] accept "Accept" -> move done
review[yours] rework "Request changes" -> move building
# Build ⇄ Review → Pull request
state backlog Backlog []
state building Building []
state review Review [ai, yours]
state pull_request Pull request [committing, commits, open, comments]
state done Done []
backlog[] start "Start" -> move building
pull_request[comments] address "Change the code" -> move building
pull_request[comments] reply_only "Only reply" -> stage open
pull_request[commits] push "Push" -> stage open
pull_request[commits] revise_commits "Request changes" -> stage committing
review[ai] approve "Approve" -> stage yours
review[ai] request_changes "Request changes" -> move building
review[yours] accept "Accept" -> move pull_request
review[yours] rework "Request changes" -> move building"#;

#[test]
fn the_usual_workflows_keep_their_columns_and_buttons() {
    let now: Vec<String> = [
        Workflow::plan_build_review(),
        Workflow::build_review(),
        Workflow::pull_request_flow(),
    ]
    .iter()
    .map(layout)
    .collect();
    assert_eq!(now.join("\n"), PRESETS);
}

#[test]
fn every_composition_is_valid() {
    let mut names = HashSet::new();
    for plan in [PlanChoice::Skip, PlanChoice::Plan] {
        for review in [ReviewChoice::None, ReviewChoice::Yours, ReviewChoice::Ai] {
            for finish in [FinishChoice::Done, FinishChoice::PullRequest] {
                // A pull request brings your review: the same workflow.
                if review == ReviewChoice::None && finish == FinishChoice::PullRequest {
                    continue;
                }
                let c = Composition {
                    plan,
                    review,
                    finish,
                    harness: Some(HarnessId::PI),
                };
                let wf = Workflow::compose(&c);
                wf.validate().unwrap_or_else(|e| panic!("{c:?}: {e}"));
                let back: Workflow = serde_json::from_str(&serde_json::to_string(&wf).unwrap()).unwrap();
                assert_eq!(back, wf);
                assert!(names.insert(wf.name.clone()), "{}", wf.name);
                if plan == PlanChoice::Skip && review == ReviewChoice::None {
                    assert_eq!(wf, Workflow::simple());
                }
                assert!(
                    wf.nodes.iter().all(
                        |n| !matches!(&n.step, Step::StartSession { harness, .. } if *harness == HarnessId::CLAUDE)
                    )
                );
                assert_eq!(wf.states.first().unwrap().id, "backlog");
                assert_eq!(wf.states.last().unwrap().id, "done");
            }
        }
    }
    let alone = Workflow::compose(&Composition {
        plan: PlanChoice::Plan,
        review: ReviewChoice::None,
        finish: FinishChoice::Done,
        harness: None,
    });
    assert_eq!(alone.name, "Plan → Build");
    assert_eq!(moves(&alone, "built"), ["done"]);
    let with_pr = |review| {
        Workflow::compose(&Composition {
            plan: PlanChoice::Skip,
            review,
            finish: FinishChoice::PullRequest,
            harness: None,
        })
    };
    assert_eq!(with_pr(ReviewChoice::None), with_pr(ReviewChoice::Yours));
    let wf = Workflow::compose(&Composition {
        plan: PlanChoice::Plan,
        review: ReviewChoice::Ai,
        finish: FinishChoice::PullRequest,
        harness: None,
    });
    assert_eq!(wf.name, "Plan → Build ⇄ Review → Pull request");
    let ids: Vec<_> = wf.states.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "backlog",
            "planning",
            "plan_review",
            "building",
            "review",
            "pull_request",
            "done"
        ]
    );
}

/// Every role in `state`'s nodes cleared, like workflows from before roles.
fn without_roles(mut wf: Workflow) -> Workflow {
    for n in &mut wf.nodes {
        match &mut n.step {
            Step::StartSession { role, .. }
            | Step::SendPrompt { role, .. }
            | Step::CaptureDocument { role, .. }
            | Step::AgentFinished { role } => *role = None,
            _ => {}
        }
    }
    wf
}

fn after(state: &str) -> Placement {
    Placement::After(state.into())
}

fn moves(wf: &Workflow, trigger: &str) -> Vec<String> {
    wf.moves_of(trigger).into_iter().map(str::to_owned).collect()
}

#[test]
fn pull_request_after_a_review_column() {
    let wf = without_roles(Workflow::plan_build_review());
    let r = wf.add_block(Block::PullRequest, &after("code_review"), None).unwrap();
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    assert_eq!(r.back_to.as_deref(), Some("building"));
    let wf = r.workflow;
    let ids: Vec<_> = wf.states.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "backlog",
            "planning",
            "plan_review",
            "building",
            "code_review",
            "pull_request",
            "done"
        ]
    );
    assert_eq!(moves(&wf, "accept"), ["pull_request"]);
    assert_eq!(moves(&wf, "merged"), ["done"]);
    assert_eq!(moves(&wf, "address"), ["building"]);
    let commit = wf.node("commit").unwrap();
    assert_eq!(
        commit.step,
        Step::Entered {
            from: vec!["code_review".into()]
        }
    );
    // The builder had no role: the comments go to that same agent.
    let address = wf.entered("building", None, "pull_request", Some("comments"));
    assert_eq!(address.len(), 1);
    assert!(matches!(
        &wf.chain(&address[0].id)[0].step,
        Step::StartSession {
            role: None,
            follow_up: Some(_),
            ..
        }
    ));
}

#[test]
fn plan_before_the_builder() {
    let wf = Workflow::build_review();
    let r = wf.add_block(Block::Plan, &after("backlog"), None).unwrap();
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    let wf = r.workflow;
    assert_eq!(moves(&wf, "start"), ["planning"]);
    let approve = wf
        .buttons("plan_review", None)
        .into_iter()
        .find(|b| b.label == "Approve plan")
        .unwrap();
    assert_eq!(approve.to.as_deref(), Some("building"));
    // Building starts from the plan: the planner carries on, or a builder starts with it.
    let build = wf.node("build").unwrap();
    assert_eq!(
        build.step,
        Step::Entered {
            from: vec!["plan_review".into()]
        }
    );
    let Step::StartSession {
        prompt,
        follow_up,
        mode,
        role,
        ..
    } = &wf.chain("build")[1].step
    else {
        panic!("a start");
    };
    assert!(prompt.contains("{{doc.plan}}"));
    assert_eq!(follow_up.as_deref(), Some(BUILD_PROMPT));
    assert_eq!(mode.as_deref(), Some("auto"));
    assert_eq!(role.as_deref(), Some("builder"));
    let plan = wf.node("plan").unwrap();
    assert_eq!(plan.state, "planning");
    assert!(matches!(
        &wf.chain("plan")[1].step,
        Step::StartSession { role: Some(r), .. } if r == "builder"
    ));
}

#[test]
fn ai_review_into_a_review_column() {
    let wf = Workflow::plan_build_review();
    let r = wf
        .add_block(Block::AiReview, &Placement::Into("code_review".into()), None)
        .unwrap();
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    assert_eq!(r.back_to.as_deref(), Some("building"));
    let wf = r.workflow;
    assert_eq!(wf.first_stage("code_review"), Some("ai"));
    let yours: Vec<_> = wf
        .buttons("code_review", Some("yours"))
        .into_iter()
        .map(|b| b.id)
        .collect();
    assert_eq!(yours, ["rework", "accept"]);
    assert!(
        wf.buttons("code_review", Some("ai"))
            .iter()
            .all(|b| b.by == PressedBy::Agents)
    );
    let back = |stage| -> Vec<String> {
        wf.entered("building", None, "code_review", Some(stage))
            .iter()
            .map(|n| n.id.clone())
            .collect()
    };
    assert_eq!(back("ai"), ["address_review"]);
    assert_eq!(back("yours"), ["rebuild"]);
    let arrive: Vec<_> = wf
        .entered("code_review", Some("ai"), "building", None)
        .iter()
        .map(|n| n.id.clone())
        .collect();
    assert_eq!(arrive, ["review"]);
}

#[test]
fn hand_made_workflows_get_issues_to_check() {
    // Simple kanban: free drags, no agents.
    let wf = Workflow::simple();
    let r = wf.add_block(Block::Review, &after("in_progress"), None).unwrap();
    let texts: Vec<&str> = r.issues.iter().map(|i| i.text.as_str()).collect();
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("Nothing in In progress moves tasks on")),
        "{texts:#?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("where no agent works yet")),
        "{texts:#?}"
    );
    assert!(
        texts.iter().any(|t| t.starts_with("Nothing moved the task on")),
        "{texts:#?}"
    );
    // Each issue points at something that's there.
    for i in &r.issues {
        assert!(r.workflow.state(&i.state).is_some(), "{i:?}");
        if let Some(n) = &i.node {
            assert!(r.workflow.node(n).is_some(), "{i:?}");
        }
    }

    let r = wf.add_block(Block::Plan, &after("backlog"), None).unwrap();
    assert!(
        r.issues
            .iter()
            .any(|i| i.state == "in_progress" && i.text.contains("picks up the approved plan")),
        "{:?}",
        r.issues
    );

    let r = wf
        .add_block(Block::AiReview, &Placement::Into("review".into()), None)
        .unwrap();
    let texts: Vec<&str> = r.issues.iter().map(|i| i.text.as_str()).collect();
    assert!(texts.iter().any(|t| t.contains("has no buttons for you")), "{texts:#?}");
    assert!(
        texts.iter().any(|t| t.starts_with("Nothing moved the task on")),
        "{texts:#?}"
    );

    // Two agents start in Building: which one gets the feedback is a guess.
    let mut wf = Workflow::plan_build_review();
    let mut helper = wf.node("build").unwrap().clone();
    helper.id = "helper".into();
    helper.step = Step::Entered { from: Vec::new() };
    let mut start_helper = wf.node("plan_2").unwrap().clone();
    start_helper.id = "helper_1".into();
    start_helper.state = "building".into();
    if let Step::StartSession { role, .. } = &mut start_helper.step {
        *role = Some("docs".into());
    }
    wf.nodes.extend([helper, start_helper]);
    wf.edges.push(Edge::then("helper", "helper_1"));
    wf.validate().unwrap();
    let r = wf.add_block(Block::PullRequest, &after("code_review"), None).unwrap();
    assert!(
        r.issues.iter().any(|i| i.text.contains("roles builder, docs")),
        "{:?}",
        r.issues
    );
}

#[test]
fn placements_that_dont_fit_are_refused() {
    let wf = Workflow::plan_build_review();
    let err = |block, at: Placement| wf.add_block(block, &at, None).unwrap_err().0;
    assert!(err(Block::Review, after("nope")).contains("no column"));
    assert!(err(Block::AiReview, after("building")).contains("goes into a review column"));
    assert!(err(Block::Plan, Placement::Into("building".into())).contains("goes after a column"));
    assert!(err(Block::PullRequest, after("done")).contains("needs a column after"));
    assert!(err(Block::AiReview, Placement::Into("backlog".into())).contains("needs a column before"));
    assert!(
        wf.add_block(Block::Review, &after("building"), Some("nope"))
            .unwrap_err()
            .0
            .contains("no column")
    );
}

#[test]
fn blocks_take_fresh_ids_and_the_workflows_harness() {
    let wf = Workflow::plan_build_review().with_harness(HarnessId::PI);
    let r = wf.add_block(Block::Plan, &after("plan_review"), None).unwrap();
    let ids: Vec<_> = r.workflow.states.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "backlog",
            "planning",
            "plan_review",
            "planning_2",
            "plan_review_2",
            "building",
            "code_review",
            "done"
        ]
    );
    let r = wf.add_block(Block::PullRequest, &after("code_review"), None).unwrap();
    assert!(
        r.workflow
            .nodes
            .iter()
            .all(|n| !matches!(&n.step, Step::StartSession { harness, .. } if *harness == HarnessId::CLAUDE))
    );
    assert_eq!(Workflow::blocks().len(), 4);
}

#[test]
fn a_built_in_block_is_recorded_and_removed_as_one() {
    let wf = Workflow::build_review();
    let r = wf.add_block(Block::Plan, &after("backlog"), None).unwrap();
    let wf = r.workflow;
    let Some(Origin::Builtin { block, place, .. }) = wf.origins.last() else {
        panic!("no record: {:?}", wf.origins);
    };
    assert_eq!(*block, Block::Plan);
    assert_eq!(place.after, "backlog");
    assert_eq!(
        place.states.values().cloned().collect::<Vec<_>>(),
        ["plan_review", "planning"]
    );
    assert!(place.nodes.contains_key("plan_ready"));

    // Both columns go, and the record with them.
    let gone = wf
        .remove_states(&["planning".into(), "plan_review".into()])
        .unwrap()
        .workflow;
    assert!(gone.state("planning").is_none() && gone.state("plan_review").is_none());
    assert!(
        !gone
            .origins
            .iter()
            .any(|o| matches!(o, Origin::Builtin { block: Block::Plan, .. })),
        "{:?}",
        gone.origins
    );
    assert_eq!(moves(&gone, "start"), ["building"]);

    // A new workflow from blocks records each of them.
    let composed = Workflow::compose(&Composition {
        plan: PlanChoice::Plan,
        review: ReviewChoice::Yours,
        finish: FinishChoice::PullRequest,
        harness: None,
    });
    let names: Vec<&str> = composed
        .origins
        .iter()
        .filter_map(|o| match o {
            Origin::Builtin { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["Plan", "Your review", "Pull request"]);
}
