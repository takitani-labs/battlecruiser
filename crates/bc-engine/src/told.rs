//! What a thread says itself about the session that it goes on with.

/// Stands at the end of what was told. `agent` had the session.
pub fn continued(agent: &str, copied: bool) -> String {
    if copied {
        format!(
            "Continued here from a session of {agent}. That session is left as it was. If it goes on there before your first message, the agent knows that too, but it is not shown here."
        )
    } else {
        format!(
            "Continued here from a session of {agent}, and not from a copy: {agent} can't make one. What you write here goes into that session. If it goes on somewhere else, the agent knows that too, but it is not shown here."
        )
    }
}

pub const CLEARED: &str = "The conversation was cleared. The agent no longer knows what is above.";

/// Stands below the message that they came with.
pub fn left_out(count: usize, what: &str) -> Option<String> {
    match count {
        0 => None,
        1 => Some(format!("This message had 1 {what}. It is not shown here.")),
        n => Some(format!(
            "This message had {n} {what}s. They are not shown here."
        )),
    }
}
