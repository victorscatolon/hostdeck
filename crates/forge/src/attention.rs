//! What asks for the attention of the user, by rules that are the same in every service.
use hostdeck_core::forge::*;

/// The first group that applies. In a list of the reviewer, only the review counts.
pub fn group(role: PullRole, pull: &PullSummary) -> Option<AttentionGroup> {
    if pull.state != PullState::Open {
        return None;
    }
    if role == PullRole::Reviewer {
        let waiting = matches!(pull.my_review, None | Some(ReviewState::Pending));
        return (waiting || pull.outdated_review).then_some(AttentionGroup::Review);
    }
    let rejected = pull
        .reviewers
        .iter()
        .any(|r| r.state == ReviewState::ChangesRequested);
    if pull.pipeline == Some(RunState::Failed) || pull.conflicts || rejected {
        return Some(AttentionGroup::Problem);
    }
    if pull.waiting_reply {
        return Some(AttentionGroup::Reply);
    }
    let green = matches!(pull.pipeline, None | Some(RunState::Success));
    (pull.mergeable && pull.approved && green && !pull.draft).then_some(AttentionGroup::Ready)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> PullSummary {
        PullSummary {
            approved: true,
            mergeable: true,
            pipeline: Some(RunState::Success),
            ..PullSummary::default()
        }
    }

    #[test]
    fn a_review_is_asked_until_done_and_again_after_new_commits() {
        let mut pull = PullSummary {
            my_review: Some(ReviewState::Pending),
            ..ready()
        };
        assert_eq!(
            group(PullRole::Reviewer, &pull),
            Some(AttentionGroup::Review)
        );
        pull.my_review = Some(ReviewState::Approved);
        assert_eq!(group(PullRole::Reviewer, &pull), None);
        pull.outdated_review = true;
        assert_eq!(
            group(PullRole::Reviewer, &pull),
            Some(AttentionGroup::Review)
        );
    }

    #[test]
    fn a_problem_comes_before_a_reply_and_a_reply_before_ready() {
        let mut pull = ready();
        assert_eq!(group(PullRole::Author, &pull), Some(AttentionGroup::Ready));
        pull.waiting_reply = true;
        assert_eq!(group(PullRole::Author, &pull), Some(AttentionGroup::Reply));
        pull.conflicts = true;
        assert_eq!(
            group(PullRole::Author, &pull),
            Some(AttentionGroup::Problem)
        );
    }

    #[test]
    fn requested_changes_are_a_problem() {
        let pull = PullSummary {
            reviewers: vec![Reviewer {
                state: ReviewState::ChangesRequested,
                ..Reviewer::default()
            }],
            ..ready()
        };
        assert_eq!(
            group(PullRole::Author, &pull),
            Some(AttentionGroup::Problem)
        );
    }

    #[test]
    fn a_draft_a_running_pipeline_or_a_closed_pull_do_not_ask_for_a_merge() {
        let changes: [fn(&mut PullSummary); 4] = [
            |p| p.draft = true,
            |p| p.pipeline = Some(RunState::Running),
            |p| p.state = PullState::Merged,
            |p| p.approved = false,
        ];
        for change in changes {
            let mut pull = ready();
            change(&mut pull);
            assert_eq!(group(PullRole::Author, &pull), None);
        }
    }
}
