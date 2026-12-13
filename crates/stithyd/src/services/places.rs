//! Where each task was and since when (`task_places`): its timeline draws
//! the columns from it. Recorded from what happens on the board.

use stithy_core::{Event, TaskEvent, TaskEventKind, place_key};
use stithy_store::{PlaceEntry, Store};
use tokio::sync::broadcast;

use super::tasks::PlaceChange;
use super::{EventBus, ServiceResult, TaskService};

/// Follows the board: a task made, a task moved.
pub fn spawn(store: Store, bus: &EventBus, tasks: &TaskService) {
    let mut events = bus.subscribe();
    let (s, t) = (store.clone(), tasks.clone());
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(Event::TaskActivity { event, .. }) => {
                    if let Err(e) = created(&s, &t, &event).await {
                        tracing::debug!(error = %e, "keeping where a new task is failed");
                    }
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(missed = n, "keeping where tasks are fell behind on the board's events");
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });
    let mut moves = tasks.subscribe_places();
    tokio::spawn(async move {
        loop {
            match moves.recv().await {
                Ok(change) => {
                    if let Err(e) = moved(&store, change).await {
                        tracing::debug!(error = %e, "keeping where a task went failed");
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(missed = n, "keeping where tasks are fell behind on moves");
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

async fn created(store: &Store, tasks: &TaskService, event: &TaskEvent) -> ServiceResult<()> {
    if event.kind != TaskEventKind::Created {
        return Ok(());
    }
    let task = match tasks.get(event.task_id).await {
        Ok(task) => task,
        Err(super::ServiceError::NotFound) => return Ok(()),
        Err(e) => return Err(e),
    };
    let entry = PlaceEntry {
        task_id: task.id,
        place: place_key(&task.state, task.stage.as_deref()),
        entered_at: task.created_at,
    };
    Ok(store.places().add(task.project_id, &entry).await?)
}

async fn moved(store: &Store, change: PlaceChange) -> ServiceResult<()> {
    let PlaceChange {
        task, from, from_since, ..
    } = change;
    let places = store.places();
    // A task from before places were kept: when it got where it was, roughly.
    if !places.known(task.id).await? {
        let entry = PlaceEntry {
            task_id: task.id,
            place: place_key(&from.0, from.1.as_deref()),
            entered_at: from_since,
        };
        places.add(task.project_id, &entry).await?;
    }
    let entry = PlaceEntry {
        task_id: task.id,
        place: place_key(&task.state, task.stage.as_deref()),
        entered_at: stithy_core::now_unix(),
    };
    Ok(places.add(task.project_id, &entry).await?)
}
