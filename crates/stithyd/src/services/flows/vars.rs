//! The values a flow's templates can use. Every flow has the input, the
//! output, the time and its project; one about a task has the task's too.
//! The engines add what only they know (a workflow's documents and
//! rounds, an automation's name).

use std::collections::HashMap;

use jiff::tz::TimeZone;
use stithy_core::{Project, Task};

use super::super::task_slug;

/// The values every flow fills in.
pub struct FlowVars<'a> {
    pub input: &'a str,
    /// What the step before passed on.
    pub output: Option<&'a str>,
    pub project: &'a Project,
    /// The task the flow is about, if any.
    pub task: Option<&'a Task>,
    pub zone: &'a TimeZone,
}

impl FlowVars<'_> {
    /// `{{input}}`, `{{output}}`, `{{now}}`, `{{date}}`, `{{project.name}}`
    /// and, with a task, `{{task.number}}`, `{{task.title}}`,
    /// `{{task.description}}`, `{{task.slug}}`, `{{task.state}}`,
    /// `{{task.stage}}`.
    pub fn values(&self) -> HashMap<String, String> {
        let now = jiff::Zoned::now().with_time_zone(self.zone.clone());
        let mut values = HashMap::from([
            ("input".to_owned(), self.input.to_owned()),
            ("output".to_owned(), self.output.unwrap_or_default().to_owned()),
            ("now".to_owned(), now.strftime("%Y-%m-%d %H:%M").to_string()),
            ("date".to_owned(), now.strftime("%Y-%m-%d").to_string()),
            ("project.name".to_owned(), self.project.name.clone()),
        ]);
        if let Some(task) = self.task {
            values.extend([
                ("task.number".to_owned(), task.number.to_string()),
                ("task.title".to_owned(), task.title.clone()),
                ("task.description".to_owned(), task.description.clone()),
                ("task.slug".to_owned(), task_slug(&task.title)),
                ("task.state".to_owned(), task.state.clone()),
                ("task.stage".to_owned(), task.stage.clone().unwrap_or_default()),
            ]);
        }
        values
    }

    /// How the editor shows them: what only a run knows in ‹angle quotes›.
    pub fn examples(project: &Project, zone: &TimeZone) -> HashMap<String, String> {
        let now = jiff::Zoned::now().with_time_zone(zone.clone());
        HashMap::from(
            [
                ("input", "‹input›".to_owned()),
                ("output", "‹output›".to_owned()),
                ("now", now.strftime("%Y-%m-%d %H:%M").to_string()),
                ("date", now.strftime("%Y-%m-%d").to_string()),
                ("project.name", project.name.clone()),
                ("task.number", "‹number›".to_owned()),
                ("task.title", "‹task title›".to_owned()),
                ("task.description", "‹task text›".to_owned()),
                ("task.slug", "‹task-slug›".to_owned()),
                ("task.state", "‹state›".to_owned()),
                ("task.stage", "‹stage›".to_owned()),
            ]
            .map(|(k, v)| (k.to_owned(), v)),
        )
    }
}
