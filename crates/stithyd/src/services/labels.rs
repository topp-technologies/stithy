//! Sensitivity labels: which models may read what (a task's files, a
//! plugin's entries), by where they run. Where the server's models run comes
//! from its config (`[[model_locations]]`); the organisation's policy
//! (`[label_policy]`) sets a floor and what each place may read.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use stithy_core::{Label, ModelLocation};
use ts_rs::TS;

/// Where models whose id starts with `model` run (`[[model_locations]]` in
/// the daemon's config); a model no rule names runs in the cloud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ModelPlace {
    pub model: String,
    pub location: ModelLocation,
}

/// `[label_policy]`: the organisation's rules for labels, which projects
/// can't loosen: the floor and what models may read apply to whatever
/// carries a label (a plugin's entries through `labels`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct LabelPolicy {
    /// The most open label anything may have: a project's default and an
    /// entry's own label are raised to it.
    pub min_label: Label,
    /// The most closed label models in the cloud read (stricter than the
    /// core's internal), and those on the organisation's servers.
    #[ts(optional)]
    pub cloud_reads_up_to: Option<Label>,
    #[ts(optional)]
    pub on_prem_reads_up_to: Option<Label>,
}

impl Default for LabelPolicy {
    fn default() -> Self {
        Self {
            min_label: Label::Public,
            cloud_reads_up_to: None,
            on_prem_reads_up_to: None,
        }
    }
}

impl LabelPolicy {
    /// The most closed label a model at `location` may read.
    fn reads_up_to(&self, location: ModelLocation) -> Label {
        let core = location.reads_up_to();
        let stricter = match location {
            ModelLocation::Cloud => self.cloud_reads_up_to,
            ModelLocation::OnPrem => self.on_prem_reads_up_to,
            ModelLocation::Local => None,
        };
        stricter.map_or(core, |s| s.min(core))
    }
}

#[derive(Clone, Default)]
pub struct LabelService {
    places: Arc<RwLock<Vec<ModelPlace>>>,
    policy: Arc<RwLock<LabelPolicy>>,
}

impl LabelService {
    /// The organisation's policy, from the config.
    pub fn set_policy(&self, policy: LabelPolicy) {
        *self.policy.write().expect("label policy") = policy;
    }

    pub fn policy(&self) -> LabelPolicy {
        self.policy.read().expect("label policy").clone()
    }

    /// Where the server's models run, from its config.
    pub fn set_places(&self, places: Vec<ModelPlace>) {
        *self.places.write().expect("model places") = places;
    }

    pub fn places(&self) -> Vec<ModelPlace> {
        self.places.read().expect("model places").clone()
    }

    /// Where `model` runs: the longest rule that names its start; unknown is the cloud.
    pub fn location(&self, model: Option<&str>) -> ModelLocation {
        let Some(model) = model else {
            return ModelLocation::Cloud;
        };
        self.places
            .read()
            .expect("model places")
            .iter()
            .filter(|p| model.starts_with(&p.model))
            .max_by_key(|p| p.model.len())
            .map_or(ModelLocation::Cloud, |p| p.location)
    }

    /// The most closed label a model may read.
    pub fn max_label(&self, model: Option<&str>) -> Label {
        self.policy().reads_up_to(self.location(model))
    }

    /// The most open label anything may have here.
    pub fn label_floor(&self) -> Label {
        self.policy().min_label
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_runs_where_the_longest_rule_naming_it_says() {
        let labels = LabelService::default();
        labels.set_places(vec![
            ModelPlace {
                model: "qwen".into(),
                location: ModelLocation::OnPrem,
            },
            ModelPlace {
                model: "qwen-local".into(),
                location: ModelLocation::Local,
            },
        ]);
        assert_eq!(labels.location(Some("qwen-local-7b")), ModelLocation::Local);
        assert_eq!(labels.location(Some("qwen-72b")), ModelLocation::OnPrem);
        assert_eq!(labels.location(Some("claude-opus")), ModelLocation::Cloud);
        assert_eq!(labels.location(None), ModelLocation::Cloud);
        assert_eq!(labels.max_label(Some("qwen-72b")), Label::Confidential);
        assert_eq!(labels.max_label(Some("claude-opus")), Label::Internal);
    }
}
