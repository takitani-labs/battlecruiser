use bc_proto::{Call, Place};

/// All that a phone may ask for: to follow what goes on and to answer. The rest is refused, and so is every call that
/// is not in this list yet.
pub fn may(call: &Call) -> bool {
    match call {
        Call::Watch
        | Call::Open { .. }
        | Call::Close { .. }
        | Call::Older { .. }
        | Call::Body { .. }
        | Call::Picture { .. }
        | Call::Send { .. }
        | Call::TakeBack { .. }
        | Call::Answer { .. }
        | Call::Seen { .. } => true,
        Call::Stop { force, .. } => !force,
        Call::Draft { place } | Call::SaveDraft { place, .. } => matches!(place, Place::Thread(_)),
        _ => false,
    }
}
