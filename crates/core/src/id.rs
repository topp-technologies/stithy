use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

macro_rules! id_type {
    ($($name:ident),*) => {$(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    )*};
}

id_type!(
    ProjectId,
    WorktreeId,
    SessionId,
    SubrunId,
    TaskId,
    DocumentId,
    TaskEventId,
    ReviewCommentId,
    ReviewReplyId,
    ProfileId,
    TaskLinkId,
    ImportSourceId,
    UploadId,
    LibraryItemId,
    RoundId,
    PageSiteId,
    PrCommentId,
    TemplateId,
    WorkflowId,
    SnapshotId,
    OutputId,
    CommandRunId,
    TaskTerminalId,
    FlowRunId,
    FlowStepId,
    UserGroupId,
    PluginCollectionId,
    RunnerId
);
