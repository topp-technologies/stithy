//! Workflows built from blocks: planning, a review, an AI review, a pull
//! request. A block brings its columns and what they do, and wires itself
//! in: the column before it moves on to it, it moves on to what came next,
//! and "Request changes" goes back to the column that builds. New workflows
//! are combinations of blocks; a block can also go into a workflow made by
//! hand, and what it can't wire with confidence is reported as an issue.

use super::*;

/// A building block of a workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "WorkflowBlock")]
pub enum Block {
    /// Planning and Plan review: an agent plans, you approve, the builder
    /// carries on with the plan.
    Plan,
    /// A column where you review: Request changes, Accept.
    Review,
    /// Rounds with a reviewer agent before your review, as the first stage of
    /// a review column.
    AiReview,
    /// Commit, check the commits, push and open a pull request, handle the
    /// reviewers' comments, finish on merge.
    PullRequest,
}

/// Where a block goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "BlockPlacement")]
pub enum Placement {
    /// Its own columns, after this one.
    After(String),
    /// Into this column, as its first stage.
    Into(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "BlockPlacementKind")]
pub enum PlacementKind {
    After,
    Into,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct BlockInfo {
    pub block: Block,
    pub name: String,
    pub description: String,
    pub placement: PlacementKind,
    /// Only for new workflows ("New from blocks"), not into an existing one.
    pub new_only: bool,
}

/// Something a block couldn't wire with confidence: look at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockIssue {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub node: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct BlockResult {
    pub workflow: Workflow,
    pub issues: Vec<BlockIssue>,
    /// Where "Request changes" goes back to, if the block has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub back_to: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ComposePlan")]
pub enum PlanChoice {
    #[default]
    #[serde(rename = "none")]
    Skip,
    Plan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ComposeReview")]
pub enum ReviewChoice {
    /// Nobody reviews: what the builder made is done. A pull request brings
    /// your review with it.
    None,
    #[default]
    Yours,
    /// An AI reviewer's rounds, then yours.
    Ai,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ComposeFinish")]
pub enum FinishChoice {
    #[default]
    Done,
    PullRequest,
}

/// A workflow from blocks: Backlog, the planning, Building, the review, the
/// finish. With none of them it is the simple kanban, where nothing is
/// automated.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct Composition {
    #[serde(default)]
    pub plan: PlanChoice,
    #[serde(default)]
    pub review: ReviewChoice,
    #[serde(default)]
    pub finish: FinishChoice,
    /// Runs every agent it starts; default Claude Code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub harness: Option<HarnessId>,
}

pub(super) const PLAN_APPENDIX: &str = "\n\nThe approved plan:\n\n{{doc.plan}}";

const AI_FEEDBACK_FRESH_PROMPT: &str = "Review feedback on task #{{task.number}}: {{task.title}}

The reviewer asked for changes (review round {{round.number}} of {{round.limit}}):

{{round.review}}

{{round.comments}}

The work so far is in this worktree. Address them, then end your turn with a short summary of what you changed.";

pub(super) type Issues = Vec<BlockIssue>;

pub(super) fn invalid<T>(m: impl Into<String>) -> Result<T, WorkflowError> {
    Err(WorkflowError(m.into()))
}

impl Block {
    pub fn info(self) -> BlockInfo {
        let (name, description, placement, new_only) = match self {
            Self::Plan => (
                "Plan",
                "Planning and Plan review before the column that builds: an agent writes a plan, you approve \
                 it or ask for changes, and the builder carries on with the approved plan.",
                PlacementKind::After,
                false,
            ),
            Self::Review => (
                "Your review",
                "A column where you look at the work: Request changes sends it back to the builder, Accept \
                 moves it on.",
                PlacementKind::After,
                false,
            ),
            Self::AiReview => (
                "AI review",
                "Before your review, a reviewer agent reviews the work in rounds and hands its review back to \
                 the builder until it approves (at most 3 rounds). Goes into a review column as its first \
                 stage.",
                PlacementKind::Into,
                false,
            ),
            Self::PullRequest => (
                "Pull request",
                "An agent commits the work, you check the commits, pushing opens the pull request; reviewers' \
                 comments are assessed by an agent and you pick what to change. A merge moves the task on.",
                PlacementKind::After,
                false,
            ),
        };
        BlockInfo {
            block: self,
            name: name.into(),
            description: description.into(),
            placement,
            new_only,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Plan => "Plan",
            Self::Review => "Your review",
            Self::AiReview => "AI review",
            Self::PullRequest => "Pull request",
        }
    }
}

/// The column Your review brings: its id and name.
const REVIEW: (&str, &str) = ("code_review", "Code review");

impl Workflow {
    pub fn blocks() -> Vec<BlockInfo> {
        [Block::Plan, Block::Review, Block::AiReview, Block::PullRequest]
            .into_iter()
            .map(Block::info)
            .collect()
    }

    /// This workflow with `block` added at `at`. `back_to` is where "Request
    /// changes" sends the work; by default the column that the one before
    /// sends it back to, else the nearest that starts an agent.
    pub fn add_block(&self, block: Block, at: &Placement, back_to: Option<&str>) -> Result<BlockResult, WorkflowError> {
        let mut wf = self.clone();
        let before: HashSet<String> = wf.nodes.iter().map(|n| n.id.clone()).collect();
        let harness = wf.agent_harness();
        let mut issues = Vec::new();
        let back = match (block, at) {
            (Block::AiReview, Placement::Into(r)) => Some(wf.ai_review(r, back_to, &mut issues)?),
            (Block::AiReview, Placement::After(_)) => {
                return invalid("AI review goes into a review column, as its first stage");
            }
            (b, Placement::Into(_)) => return invalid(format!("{} goes after a column", b.name())),
            (b, Placement::After(a)) => wf.put(b, a, back_to, REVIEW, &mut issues)?,
        };
        // Its agents run like the workflow's.
        for n in wf.nodes.iter_mut().filter(|n| !before.contains(&n.id)) {
            super::set_harness(&mut n.step, &harness);
        }
        wf.validate()?;
        Ok(BlockResult {
            workflow: wf,
            issues,
            back_to: back,
        })
    }

    /// A new workflow from blocks.
    pub fn compose(c: &Composition) -> Self {
        let pr = c.finish == FinishChoice::PullRequest;
        if c.plan == PlanChoice::Skip && c.review == ReviewChoice::None && !pr {
            return Self::simple();
        }
        let ai = c.review == ReviewChoice::Ai;
        let reviewed = c.review != ReviewChoice::None || pr;
        let mut wf = Self::base();
        // Named first: each block is checked as it goes in.
        wf.name = compose_name(c);
        let mut issues = Vec::new();
        if c.plan == PlanChoice::Plan {
            wf.put(Block::Plan, "backlog", None, REVIEW, &mut issues)
                .expect("planning fits the base");
        }
        let (review, name) = if ai {
            ("review", "Review")
        } else {
            ("code_review", "Code review")
        };
        if reviewed {
            wf.put(Block::Review, "building", None, (review, name), &mut issues)
                .expect("a review fits the base");
        }
        if ai {
            wf.ai_review(review, None, &mut issues)
                .expect("an AI review fits the review");
        }
        if pr {
            wf.put(Block::PullRequest, review, None, REVIEW, &mut issues)
                .expect("a pull request fits after the review");
        }
        debug_assert!(issues.is_empty(), "{issues:?}");
        if c.plan != PlanChoice::Skip
            && let Some(start) = wf.nodes.iter_mut().find(|n| n.id == "start")
        {
            start.label = Some("Start planning".into());
            start.step = Step::Button {
                input: extra_instructions(true),
                by: PressedBy::People,
            };
        }
        wf.name = compose_name(c);
        wf.with_harness(c.harness.clone().unwrap_or(HarnessId::DEFAULT))
    }

    /// Backlog → Building → Done: a builder works on its own.
    fn base() -> Self {
        let mut wf = Self::preset(
            "",
            &[("backlog", "Backlog"), ("building", "Building"), ("done", "Done")],
        );
        let builder = || Some("builder");
        wf.button(
            "backlog",
            "start",
            "Start",
            extra_instructions(false),
            PressedBy::People,
            "building",
        );
        wf.on_entry(
            "building",
            "build",
            &["backlog"],
            vec![
                Step::EnsureWorktree { name: None, base: None },
                start(builder(), None, Some("auto"), BUILDER_PROMPT),
            ],
        );
        wf.row(
            "building",
            "built",
            Some("Built"),
            Step::AgentFinished {
                role: Some("builder".into()),
            },
            vec![capture("summary", builder()), move_to("done")],
        );
        wf.on_entry("done", "finish", &[], vec![Step::StopSessions { role: None }]);
        wf
    }

    /// Planning and Plan review after `a`; the column `a` moved on to builds
    /// from the plan.
    fn plan(&mut self, a: &str, issues: &mut Issues) -> Result<(), WorkflowError> {
        let ai = self.column(a)?;
        let Some(b) = self.next_of(a) else {
            return invalid(format!(
                "Plan needs a column after {} that builds from the plan",
                self.state_name(a)
            ));
        };
        let (role, roles) = self.builder_role(&b);
        let ids = self.insert_states(ai, &[("planning", "Planning"), ("plan_review", "Plan review")]);
        let (planning, review) = (ids[0].clone(), ids[1].clone());
        self.redirect(a, &b, &planning, issues);
        let r = role.as_deref();
        self.on_entry(
            &planning,
            "plan",
            &[a],
            vec![
                Step::EnsureWorktree { name: None, base: None },
                // The planner becomes the builder: it knows the code it read.
                start(r, None, None, PLAN_PROMPT),
            ],
        );
        self.on_entry(
            &planning,
            "replan",
            &[review.as_str()],
            vec![send(r, REVISE_PLAN_PROMPT, None)],
        );
        self.row(
            &planning,
            "plan_ready",
            Some("Plan ready"),
            Step::AgentFinished { role: role.clone() },
            vec![capture("plan", r), move_to(&review)],
        );
        self.button(
            &review,
            "revise_plan",
            "Request changes",
            feedback(),
            PressedBy::People,
            &planning,
        );
        self.button(&review, "approve", "Approve plan", None, PressedBy::People, &b);
        self.hand_plan(a, &b, &review, role, &roles, issues);
        Ok(())
    }

    /// What B started for tasks from `a` now starts after the plan
    /// (approved in `review`), with it: the planner carries on as the builder,
    /// or a builder starts with the plan.
    fn hand_plan(
        &mut self,
        a: &str,
        b: &str,
        review: &str,
        role: Option<String>,
        roles: &[Option<String>],
        issues: &mut Issues,
    ) {
        let (b, review) = (b.to_owned(), review.to_owned());
        self.rewrite_from(&b, a, std::slice::from_ref(&review));
        let arrivals: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| n.state == b && n.stages.is_empty())
            .filter(|n| matches!(&n.step, Step::Entered { from } if from.is_empty() || from.contains(&review)))
            .map(|n| n.id.clone())
            .collect();
        let steps: Vec<String> = arrivals
            .iter()
            .flat_map(|t| self.chain(t).into_iter().map(|n| n.id.clone()).collect::<Vec<_>>())
            .collect();
        let mut handed = false;
        for n in self.nodes.iter_mut().filter(|n| steps.contains(&n.id)) {
            if let Step::StartSession {
                prompt,
                mode,
                role: start_role,
                follow_up,
                ..
            } = &mut n.step
                && *start_role == role
            {
                follow_up.get_or_insert_with(|| BUILD_PROMPT.into());
                mode.get_or_insert_with(|| "auto".into());
                if !prompt.contains("doc.plan") {
                    prompt.push_str(PLAN_APPENDIX);
                }
                handed = true;
            }
        }
        if !handed {
            issues.push(BlockIssue {
                state: b.clone(),
                node: None,
                text: format!(
                    "Nothing in {} picks up the approved plan when a task comes from {}: add a step that \
                     starts the builder, or sends the running agent the plan ({{{{doc.plan}}}}).",
                    self.state_name(&b),
                    self.state_name(&review)
                ),
            });
        }
        if roles.len() > 1 {
            issues.push(self.roles_issue(&b, roles, role.as_deref(), "plan"));
        }
    }

    /// A review column `id` after `a`; returns where its "Request changes" goes.
    fn review(
        &mut self,
        a: &str,
        id: &str,
        name: &str,
        back_to: Option<&str>,
        issues: &mut Issues,
    ) -> Result<String, WorkflowError> {
        let ai = self.column(a)?;
        let Some(b) = self.next_of(a) else {
            return invalid(format!(
                "Your review needs a column after {} for accepted work, e.g. Done",
                self.state_name(a)
            ));
        };
        let back = self.back_to(back_to, ai)?;
        let r = self.insert_states(ai, &[(id, name)]).remove(0);
        self.redirect(a, &b, &r, issues);
        self.button(&r, "rework", "Request changes", feedback(), PressedBy::People, &back);
        self.button(&r, "accept", "Accept", None, PressedBy::People, &b);
        let rewired = self.rewrite_from(&b, a, std::slice::from_ref(&r));
        self.rewired_issues(&b, a, &r, rewired, issues);

        let (role, roles) = self.builder_role(&back);
        let starts = self.starts_agents(&back);
        let rebuild = self.on_entry(
            &back,
            "rebuild",
            &[r.as_str()],
            // The builder carries on; without one, a new one starts.
            vec![with_follow_up(
                start(role.as_deref(), None, Some("auto"), REWORK_START_PROMPT),
                REWORK_PROMPT,
            )],
        );
        self.builder_issues(&back, &rebuild, starts, &roles, role.as_deref(), issues);
        self.ensure_finish(&back, role.as_deref(), &r, issues);
        Ok(back)
    }

    /// AI review rounds as the first stage of column `r`; returns where its
    /// "Request changes" goes.
    fn ai_review(&mut self, r: &str, back_to: Option<&str>, issues: &mut Issues) -> Result<String, WorkflowError> {
        let before: HashSet<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
        let back = self.ai_review_into(r, back_to, issues)?;
        // Recorded like the blocks with columns of their own, so the editor
        // can show it in its column.
        self.origins.push(Origin::Builtin {
            block: Block::AiReview,
            name: Block::AiReview.name().to_owned(),
            place: Placed {
                after: back.clone(),
                next: None,
                back_to: Some(back.clone()),
                states: [("review".to_owned(), r.to_owned())].into(),
                nodes: self
                    .nodes
                    .iter()
                    .filter(|n| !before.contains(&n.id))
                    .map(|n| (n.id.clone(), n.id.clone()))
                    .collect(),
                ..Placed::default()
            },
        });
        Ok(back)
    }

    fn ai_review_into(&mut self, r: &str, back_to: Option<&str>, issues: &mut Issues) -> Result<String, WorkflowError> {
        let ri = self.column(r)?;
        if ri == 0 {
            return invalid(format!(
                "AI review needs a column before {} where the work is built",
                self.state_name(r)
            ));
        }
        let back = self.back_to(back_to, ri - 1)?;
        if back == r {
            return invalid("Request changes must go back to another column than the review");
        }
        let state = self.states.iter_mut().find(|s| s.id == r).expect("checked");
        let ai = ["ai", "ai_review", "ai_2"]
            .into_iter()
            .find(|id| !state.stages.iter().any(|s| s.id == *id))
            .expect("a free stage id")
            .to_owned();
        let human: Vec<String> = if state.stages.is_empty() {
            state.stages = vec![
                Stage {
                    id: ai.clone(),
                    name: "AI review".into(),
                },
                Stage {
                    id: "yours".into(),
                    name: "Your review".into(),
                },
            ];
            vec!["yours".into()]
        } else {
            let old = state.stages.iter().map(|s| s.id.clone()).collect();
            state.stages.insert(
                0,
                Stage {
                    id: ai.clone(),
                    name: "AI review".into(),
                },
            );
            old
        };
        // What the column did is now the human part's.
        for n in self
            .nodes
            .iter_mut()
            .filter(|n| n.state == r && n.stages.is_empty() && n.step.trigger().is_some())
        {
            n.stages = human.clone();
        }
        let yours = human[0].clone();
        // Arrivals in the column, from wherever they come.
        let mut from: Vec<String> = Vec::new();
        for n in &self.nodes {
            if n.state != r
                && let Step::MoveTo { to, .. } = &n.step
                && to == r
                && !from.contains(&n.state)
                && n.state != ANY_STATE
            {
                from.push(n.state.clone());
            }
        }
        if from.is_empty() {
            from.push(back.clone());
        }
        let from: Vec<&str> = from.iter().map(String::as_str).collect();
        let reviewer = || Some("reviewer");
        let entry = self.on_entry(
            r,
            "review",
            &from,
            vec![with_follow_up(
                start(reviewer(), Some("code-reviewer"), None, REVIEWER_PROMPT),
                REVIEWER_FOLLOW_UP_PROMPT,
            )],
        );
        let input = |label: &str, required: bool, placeholder: Option<&str>| {
            Some(InputSpec {
                label: label.into(),
                required,
                placeholder: placeholder.map(str::to_owned),
            })
        };
        let only_ai = [ai.as_str()];
        self.row_in(
            r,
            &only_ai,
            "request_changes",
            Some("Request changes"),
            Step::Button {
                input: input("Review", true, Some("What must change, and why")),
                by: PressedBy::Agents,
            },
            vec![
                Step::RecordRound {
                    loop_name: review_loop(),
                    verdict: Verdict::Changes,
                    limit: Some(3),
                    then: Some(r.into()),
                    then_stage: Some(yours.clone()),
                },
                move_to(&back),
            ],
        );
        self.row_in(
            r,
            &only_ai,
            "approve",
            Some("Approve"),
            Step::Button {
                input: input("Review (optional)", false, None),
                by: PressedBy::Agents,
            },
            vec![
                Step::RecordRound {
                    loop_name: review_loop(),
                    verdict: Verdict::Approved,
                    limit: None,
                    then: None,
                    then_stage: None,
                },
                set_stage(&yours),
            ],
        );
        self.row_in(
            r,
            &only_ai,
            "remind",
            Some("Reviewer stopped"),
            Step::AgentFinished {
                role: Some("reviewer".into()),
            },
            vec![send(reviewer(), REMIND_REVIEWER_PROMPT, Some(1))],
        );
        // Approved, or the round limit was reached: the reviewer is done, you look.
        self.row_in(
            r,
            &[yours.as_str()],
            "reviewed",
            None,
            Step::Entered { from: Vec::new() },
            vec![Step::StopSessions {
                role: Some("reviewer".into()),
            }],
        );
        if !self.nodes.iter().any(|n| {
            n.state == r && matches!(n.step, Step::Button { .. }) && n.stages.iter().any(|s| human.contains(s))
        }) {
            issues.push(BlockIssue {
                state: r.into(),
                node: None,
                text: format!(
                    "After the AI review, {} has no buttons for you: add Accept and Request changes.",
                    self.state_name(r)
                ),
            });
        }

        // Back in the builder's column: whose review it is.
        let any_from_r: Vec<String> = human.iter().map(|s| format!("{r}:{s}")).collect();
        for n in self.nodes.iter_mut().filter(|n| n.state == back) {
            if let Step::Entered { from } = &mut n.step
                && from.iter().any(|f| f == r)
            {
                from.retain(|f| f != r);
                for f in &any_from_r {
                    if !from.contains(f) {
                        from.push(f.clone());
                    }
                }
            }
        }
        let (role, roles) = self.builder_role(&back);
        let starts = self.starts_agents(&back);
        let from_ai = format!("{r}:{ai}");
        let address = self.on_entry(
            &back,
            "address_review",
            &[from_ai.as_str()],
            vec![with_follow_up(
                start(role.as_deref(), None, Some("auto"), AI_FEEDBACK_FRESH_PROMPT),
                REVIEW_FEEDBACK_PROMPT,
            )],
        );
        self.builder_issues(&back, &address, starts, &roles, role.as_deref(), issues);
        self.ensure_finish(&back, role.as_deref(), r, issues);
        if !self.saves_summary(&back) {
            issues.push(BlockIssue {
                state: r.into(),
                node: Some(entry),
                text: format!(
                    "The reviewer reads the builder's summary, but {} doesn't save one: add \"Save the answer \
                     as a document\" named summary when its agent finishes.",
                    self.state_name(&back)
                ),
            });
        }
        Ok(back)
    }

    /// The pull request column after `a`; a merge moves on to what came
    /// after `a`. Returns where "Change the code" goes.
    fn pull_request(&mut self, a: &str, back_to: Option<&str>, issues: &mut Issues) -> Result<String, WorkflowError> {
        let ai = self.column(a)?;
        let Some(b) = self.next_of(a) else {
            return invalid(format!(
                "Pull request needs a column after {} for merged tasks, e.g. Done",
                self.state_name(a)
            ));
        };
        let back = self.back_to(back_to, ai)?;
        let pr = self.insert_states(ai, &[("pull_request", "Pull request")]).remove(0);
        self.stages(
            &pr,
            &[
                ("committing", "Committing"),
                ("commits", "Check commits"),
                ("open", "Open"),
                ("comments", "Comments"),
            ],
        );
        self.redirect(a, &b, &pr, issues);
        let rewired = self.rewrite_from(&b, a, std::slice::from_ref(&pr));
        self.rewired_issues(&b, a, &pr, rewired, issues);
        let triager = || Some("triager");
        let committer = || Some("committer");
        let on = |on: &[PrEvent]| Step::PullRequest { on: on.to_vec() };
        let at = |stage: &str| format!("{pr}:{stage}");

        // An agent commits the work; you check the commits before they're pushed.
        self.on_entry(
            &pr,
            "commit",
            &[a],
            vec![
                // The builder stays: it carries on if reviewers want changes.
                Step::StopSessions {
                    role: Some("reviewer".into()),
                },
                Step::StopSessions {
                    role: Some("committer".into()),
                },
                start(committer(), None, Some("auto"), COMMIT_PROMPT),
            ],
        );
        self.row_in(
            &pr,
            &["committing"],
            "committed",
            Some("Committed"),
            Step::AgentFinished {
                role: Some("committer".into()),
            },
            vec![set_stage("commits")],
        );
        self.row_in(
            &pr,
            &["commits"],
            "push",
            Some("Push"),
            Step::Button {
                input: None,
                by: PressedBy::People,
            },
            vec![set_stage("open")],
        );
        self.row_in(
            &pr,
            &["commits"],
            "revise_commits",
            Some("Request changes"),
            Step::Button {
                input: feedback(),
                by: PressedBy::People,
            },
            vec![set_stage("committing")],
        );
        self.row_in(
            &pr,
            &["committing"],
            "recommit",
            None,
            Step::Entered {
                from: vec![at("commits")],
            },
            vec![send(committer(), COMMIT_FEEDBACK_PROMPT, None)],
        );
        // The commits are approved: the committer is done; the builder waits for reviewers.
        self.row_in(
            &pr,
            &["open"],
            "publish",
            None,
            Step::Entered {
                from: vec![at("commits")],
            },
            vec![
                Step::StopSessions {
                    role: Some("committer".into()),
                },
                Step::Push { remote: None },
                Step::OpenPullRequest {
                    title: None,
                    body: None,
                    base: None,
                    draft: false,
                    command: None,
                },
                Step::PostReplies,
            ],
        );
        // Reviewers say something: an agent assesses it, you decide.
        self.row_in(
            &pr,
            &["open", "comments"],
            "new_comments",
            Some("New comments"),
            on(&[PrEvent::Comments]),
            vec![
                Step::StopSessions {
                    role: Some("triager".into()),
                },
                start(triager(), None, None, TRIAGE_PROMPT),
            ],
        );
        self.row_in(
            &pr,
            &["open", "comments"],
            "assessed",
            Some("Comments assessed"),
            Step::AgentFinished {
                role: Some("triager".into()),
            },
            vec![
                Step::StopSessions {
                    role: Some("triager".into()),
                },
                set_stage("comments"),
            ],
        );
        self.row_in(
            &pr,
            &["comments"],
            "address",
            Some("Change the code"),
            Step::Button {
                input: Some(InputSpec {
                    label: "Notes for the builder (optional)".into(),
                    required: false,
                    placeholder: None,
                }),
                by: PressedBy::People,
            },
            vec![move_to(&back)],
        );
        let (role, roles) = self.builder_role(&back);
        let starts = self.starts_agents(&back);
        let from_comments = at("comments");
        let address = self.on_entry(
            &back,
            "address_comments",
            &[from_comments.as_str()],
            // The builder that did the work, else a fresh one.
            vec![with_follow_up(
                start(role.as_deref(), None, Some("auto"), PR_CHANGES_PROMPT),
                PR_CHANGES_FOLLOW_UP_PROMPT,
            )],
        );
        self.builder_issues(&back, &address, starts, &roles, role.as_deref(), issues);
        let forward = self.next_of(&back).unwrap_or_else(|| pr.clone());
        self.ensure_finish(&back, role.as_deref(), &forward, issues);
        self.row_in(
            &pr,
            &["comments"],
            "reply_only",
            Some("Only reply"),
            Step::Button {
                input: None,
                by: PressedBy::People,
            },
            vec![set_stage("open")],
        );
        self.row_in(
            &pr,
            &["open"],
            "answered",
            None,
            Step::Entered {
                from: vec![at("comments")],
            },
            vec![Step::PostReplies],
        );
        self.row(&pr, "merged", Some("Merged"), on(&[PrEvent::Merged]), vec![move_to(&b)]);
        if !self.saves_summary(&back) {
            issues.push(BlockIssue {
                state: pr.clone(),
                node: None,
                text: format!(
                    "The pull request's description and the comment triage use the builder's summary, but {} \
                     doesn't save one: add \"Save the answer as a document\" named summary when its agent \
                     finishes.",
                    self.state_name(&back)
                ),
            });
        }
        Ok(back)
    }

    // ----- Wiring

    /// The index of column `id`.
    pub(super) fn column(&self, id: &str) -> Result<usize, WorkflowError> {
        self.states
            .iter()
            .position(|s| s.id == id)
            .map_or_else(|| invalid(format!("there is no column {id:?}")), Ok)
    }

    pub(super) fn state_name(&self, id: &str) -> String {
        self.state(id).map_or_else(|| id.to_owned(), |s| s.name.clone())
    }

    /// Where `a` moves tasks on to: the nearest later column one of its
    /// chains moves to, else the next column.
    pub(super) fn next_of(&self, a: &str) -> Option<String> {
        let ai = self.column(a).ok()?;
        let index = |id: &str| self.states.iter().position(|s| s.id == id);
        self.nodes
            .iter()
            .filter(|n| n.state == a)
            .filter_map(|n| match &n.step {
                Step::MoveTo { to, .. } => index(to).filter(|i| *i > ai),
                _ => None,
            })
            .min()
            .or_else(|| (ai + 1 < self.states.len()).then_some(ai + 1))
            .map(|i| self.states[i].id.clone())
    }

    fn fragment_of(block: Block, review: (&str, &str)) -> Option<BlockFragment> {
        let mut wf = Self::base();
        let mut issues = Vec::new();
        let (first, last) = match block {
            Block::Plan => {
                wf.plan("backlog", &mut issues).ok()?;
                ("planning", "plan_review")
            }
            Block::Review => {
                wf.review("building", review.0, review.1, None, &mut issues).ok()?;
                (review.0, review.0)
            }
            Block::PullRequest => {
                wf.review("building", REVIEW.0, REVIEW.1, None, &mut issues).ok()?;
                wf.pull_request(REVIEW.0, None, &mut issues).ok()?;
                ("pull_request", "pull_request")
            }
            Block::AiReview => return None,
        };
        wf.extract_block(first, last).ok().map(|(f, _)| f)
    }

    /// Puts built-in `block` after `a` as its fragment, wired like a team's
    /// block, then what a fragment can't say: the plan handed to the
    /// builder. Records where it went; returns where Request changes goes.
    fn put(
        &mut self,
        block: Block,
        a: &str,
        back_to: Option<&str>,
        review: (&str, &str),
        issues: &mut Issues,
    ) -> Result<Option<String>, WorkflowError> {
        let Some(frag) = Self::fragment_of(block, review) else {
            return invalid(format!("{} goes into a column", block.name()));
        };
        self.column(a)?;
        let a_name = self.state_name(a);
        let Some(b) = self.next_of(a) else {
            return invalid(match block {
                Block::Plan => format!("Plan needs a column after {a_name} that builds from the plan"),
                Block::Review => format!("Your review needs a column after {a_name} for accepted work, e.g. Done"),
                _ => format!(
                    "{} needs a column after {a_name} for merged tasks, e.g. Done",
                    block.name()
                ),
            });
        };
        let (role, roles) = self.builder_role(&b);
        let (r, place) = self.insert_block(&frag, a, back_to)?;
        *self = r.workflow;
        let mut found = r.issues;
        let id = |k: &str| place.states.get(k).cloned().unwrap_or_default();
        // The rewiring of B for tasks from the block is the block's own, below.
        let mine = |i: &BlockIssue| i.state == b && i.text.starts_with("This ran when tasks came from");
        match block {
            Block::Plan => {
                found.retain(|i| !mine(i));
                // The planner is the builder that carries on.
                let planning = id("planning");
                for n in self.nodes.iter_mut().filter(|n| n.state == planning) {
                    super::fragment::set_role(&mut n.step, role.as_deref());
                }
                self.hand_plan(a, &b, &id("plan_review"), role, &roles, &mut found);
            }
            Block::Review | Block::PullRequest | Block::AiReview => {}
        }
        issues.extend(found);
        self.origins.push(Origin::Builtin {
            block,
            name: block.name().to_owned(),
            place,
        });
        Ok(r.back_to)
    }

    /// Adds columns after index `after`, with ids made unique; returns them.
    pub(super) fn insert_states(&mut self, after: usize, list: &[(&str, &str)]) -> Vec<String> {
        let mut ids = Vec::new();
        for (k, (id, name)) in list.iter().enumerate() {
            let mut fresh = (*id).to_owned();
            let mut n = 2;
            while self.states.iter().any(|s| s.id == fresh) {
                fresh = format!("{id}_{n}");
                n += 1;
            }
            self.states.insert(
                after + 1 + k,
                WorkflowState {
                    id: fresh.clone(),
                    name: (*name).into(),
                    stages: Vec::new(),
                },
            );
            ids.push(fresh);
        }
        ids
    }

    /// `a`'s moves to `b` go to `to` instead.
    pub(super) fn redirect(&mut self, a: &str, b: &str, to: &str, issues: &mut Issues) {
        let mut moved = false;
        for n in self.nodes.iter_mut().filter(|n| n.state == a) {
            if let Step::MoveTo { to: t, .. } = &mut n.step
                && t == b
            {
                *t = to.to_owned();
                moved = true;
            }
        }
        if !moved {
            issues.push(BlockIssue {
                state: a.into(),
                node: None,
                text: format!(
                    "Nothing in {} moves tasks on to {}: add a button or a move there, or move tasks over by hand.",
                    self.state_name(a),
                    self.state_name(to)
                ),
            });
        }
    }

    /// `b`'s "task entered" triggers for tasks from `a` (any of its stages)
    /// wait for tasks from `new` instead; returns those it changed.
    pub(super) fn rewrite_from(&mut self, b: &str, a: &str, new: &[String]) -> Vec<String> {
        let mut changed = Vec::new();
        let prefix = format!("{a}:");
        for n in self.nodes.iter_mut().filter(|n| n.state == b) {
            if let Step::Entered { from } = &mut n.step
                && from.iter().any(|f| f == a || f.starts_with(&prefix))
            {
                from.retain(|f| f != a && !f.starts_with(&prefix));
                for x in new {
                    if !from.contains(x) {
                        from.push(x.clone());
                    }
                }
                changed.push(n.id.clone());
            }
        }
        changed
    }

    pub(super) fn rewired_issues(&self, b: &str, a: &str, new: &str, rewired: Vec<String>, issues: &mut Issues) {
        for node in rewired {
            issues.push(BlockIssue {
                state: b.into(),
                node: Some(node),
                text: format!(
                    "This ran when tasks came from {}; they now come from {}, so it runs then. Check it still \
                     fits.",
                    self.state_name(a),
                    self.state_name(new)
                ),
            });
        }
    }

    /// Where "Request changes" goes: the column given, else where the column
    /// at `upto` already sends work back to, else the nearest column up to it
    /// that starts a builder, else that column itself.
    pub(super) fn back_to(&self, given: Option<&str>, upto: usize) -> Result<String, WorkflowError> {
        if let Some(id) = given {
            self.column(id)?;
            return Ok(id.to_owned());
        }
        let here = &self.states[upto].id;
        let index = |id: &str| self.states.iter().position(|s| s.id == id);
        let sent_back = self
            .nodes
            .iter()
            .filter(|n| &n.state == here)
            .filter_map(|n| match &n.step {
                Step::MoveTo { to, .. } => index(to).filter(|i| *i < upto),
                _ => None,
            })
            .max();
        if let Some(i) = sent_back {
            return Ok(self.states[i].id.clone());
        }
        let builds = (0..=upto).rev().find(|i| {
            let id = &self.states[*i].id;
            self.nodes.iter().any(|n| {
                &n.state == id
                    && match &n.step {
                        Step::StartSession { role, agent, .. } => {
                            role.as_deref() != Some("reviewer") && agent.as_deref() != Some("code-reviewer")
                        }
                        _ => false,
                    }
            })
        });
        Ok(self.states[builds.unwrap_or(upto)].id.clone())
    }

    /// The role of the agent that builds in `state` (its first start's), and
    /// every role started there.
    pub(super) fn builder_role(&self, state: &str) -> (Option<String>, Vec<Option<String>>) {
        let mut roles: Vec<Option<String>> = Vec::new();
        for n in self.nodes.iter().filter(|n| n.state == state) {
            if let Step::StartSession { role, .. } = &n.step
                && !roles.contains(role)
            {
                roles.push(role.clone());
            }
        }
        match roles.first() {
            Some(first) => (first.clone(), roles),
            // Fanned-out helpers aren't the builder; one starts for changes.
            None => (Some("builder".into()), roles),
        }
    }

    pub(super) fn starts_agents(&self, state: &str) -> bool {
        self.nodes
            .iter()
            .any(|n| n.state == state && matches!(n.step, Step::StartSession { .. }))
    }

    pub(super) fn roles_issue(
        &self,
        state: &str,
        roles: &[Option<String>],
        chosen: Option<&str>,
        node: &str,
    ) -> BlockIssue {
        let names: Vec<String> = roles
            .iter()
            .map(|r| r.clone().unwrap_or_else(|| "(none)".into()))
            .collect();
        BlockIssue {
            state: state.into(),
            node: self.node(node).map(|n| n.id.clone()),
            text: format!(
                "{} starts agents with the roles {}; this goes to {}. Change the role if another agent builds.",
                self.state_name(state),
                names.join(", "),
                chosen.unwrap_or("(none)")
            ),
        }
    }

    pub(super) fn builder_issues(
        &self,
        back: &str,
        node: &str,
        started: bool,
        roles: &[Option<String>],
        role: Option<&str>,
        issues: &mut Issues,
    ) {
        if !started {
            issues.push(BlockIssue {
                state: back.into(),
                node: Some(node.into()),
                text: format!(
                    "Request changes goes back to {}, where no agent works yet: a builder starts there for the \
                     feedback. Pick another column if the work is built elsewhere.",
                    self.state_name(back)
                ),
            });
        }
        if roles.len() > 1 {
            issues.push(self.roles_issue(back, roles, role, node));
        }
    }

    /// When the builder in `back` finishes, the task moves on: adds that
    /// unless something there already does.
    pub(super) fn ensure_finish(&mut self, back: &str, role: Option<&str>, to: &str, issues: &mut Issues) {
        let moves_on = self.nodes.iter().any(|n| {
            n.state == back
                && matches!(&n.step, Step::AgentFinished { role: r } if r.is_none() || r.as_deref() == role)
                && self.chain(&n.id).iter().any(|c| matches!(c.step, Step::MoveTo { .. }))
        });
        if moves_on {
            return;
        }
        let id = self.row(
            back,
            "built",
            Some("Built"),
            Step::AgentFinished {
                role: role.map(str::to_owned),
            },
            vec![capture("summary", role), move_to(to)],
        );
        issues.push(BlockIssue {
            state: back.into(),
            node: Some(id),
            text: format!(
                "Nothing moved the task on when the agent in {} finished: this was added and moves it to {}.",
                self.state_name(back),
                self.state_name(to)
            ),
        });
    }

    pub(super) fn saves_summary(&self, state: &str) -> bool {
        self.nodes
            .iter()
            .any(|n| n.state == state && matches!(&n.step, Step::CaptureDocument { name, .. } if name == "summary"))
    }

    /// The harness the workflow's agents run in.
    pub(super) fn agent_harness(&self) -> HarnessId {
        self.nodes
            .iter()
            .find_map(|n| match &n.step {
                Step::StartSession { harness, .. } => Some(harness.clone()),
                _ => None,
            })
            .unwrap_or(HarnessId::DEFAULT)
    }
}

fn compose_name(c: &Composition) -> String {
    let pr = c.finish == FinishChoice::PullRequest;
    let review = match c.review {
        ReviewChoice::Ai => " ⇄ Review",
        ReviewChoice::None if !pr => "",
        _ => " → Review",
    };
    let mut name = match c.plan {
        PlanChoice::Skip => format!("Build{review}"),
        PlanChoice::Plan => format!("Plan → Build{review}"),
    };
    if pr {
        name.push_str(" → Pull request");
    }
    name
}

#[cfg(test)]
mod tests;
