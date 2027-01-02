use bc_proto::{Call, Place};

/// All that a phone may ask for: to follow what goes on, to answer, and to put a thread away. The rest is refused, and
/// so is every call that is not in this list yet. What a subagent did has an id like a thread or an item, so the core
/// refuses that.
pub fn may(call: &Call) -> bool {
    match call {
        Call::Watch
        | Call::Open { .. }
        | Call::Close { .. }
        | Call::Older { .. }
        | Call::Body { .. }
        | Call::Picture { .. }
        | Call::QuickReplies { .. }
        | Call::Send { by: None, .. }
        | Call::TakeBack { .. }
        | Call::Answer { .. }
        | Call::Seen { .. }
        | Call::SnoozeThread { .. }
        | Call::UnsnoozeThread { .. }
        | Call::CloseThread { .. }
        | Call::WriteDown { .. }
        | Call::Push { .. }
        | Call::Links
        | Call::SaveLink { .. }
        | Call::UpdateLink { .. }
        | Call::DeleteLink { .. }
        | Call::AttachLink { .. } => true,
        Call::Stop { force, .. } => !force,
        Call::Draft { place } | Call::SaveDraft { place, .. } => matches!(place, Place::Thread(_)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::ThreadId;

    #[test]
    fn a_phone_puts_threads_away_and_changes_nothing_else_about_them() {
        let thread = ThreadId(1);
        for call in [
            Call::SnoozeThread { thread },
            Call::UnsnoozeThread { thread },
            Call::CloseThread {
                thread,
                stop: false,
            },
            Call::CloseThread { thread, stop: true },
            Call::Stop {
                thread,
                force: false,
            },
        ] {
            assert!(may(&call), "{call:?}");
        }
        for call in [
            Call::ReopenThread { thread },
            Call::Rename {
                thread,
                title: "x".into(),
            },
            Call::RemoveWorktree { thread },
            Call::Stop {
                thread,
                force: true,
            },
        ] {
            assert!(!may(&call), "{call:?}");
        }
    }
}
