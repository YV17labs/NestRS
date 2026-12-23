use nest_rs::core::{Problem, ToProblem, code};
use nest_rs::mail::MailError;
use nest_rs::queue::QueueError;
use nest_rs::seaorm::ServiceError;
use uuid::Uuid;

const ALREADY_PUBLISHED: Problem = Problem::new(409, code::CONFLICT).with_type(
    "https://publish.example/problems/post-already-published",
    "Post already published",
);

#[derive(Debug, thiserror::Error)]
pub enum PostError {
    #[error("post {id} is already published")]
    AlreadyPublished { id: Uuid },
    #[error(transparent)]
    Service(#[from] ServiceError),
    #[error("the post's announcement could not be queued")]
    Queue(#[from] QueueError),
    #[error("the post's mail could not be written")]
    Mail(#[from] MailError),
}

impl ToProblem for PostError {
    fn to_problem(&self) -> Option<Problem> {
        match self {
            PostError::AlreadyPublished { .. } => {
                Some(ALREADY_PUBLISHED.with_detail(self.to_string()))
            }
            PostError::Service(svc) => svc.to_problem(),
            PostError::Queue(_) | PostError::Mail(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use nest_rs::core::{ToProblem, code};
    use nest_rs::mail::{MailError, Mailbox};
    use nest_rs::queue::QueueError;
    use uuid::Uuid;

    use super::PostError;

    #[test]
    fn a_post_published_twice_answers_its_problem_type() {
        let err = PostError::AlreadyPublished { id: Uuid::nil() };
        let problem = err.to_problem().expect("a client error");

        assert_eq!((problem.status(), problem.code()), (409, code::CONFLICT));
        assert_eq!(
            problem.type_uri(),
            Some("https://publish.example/problems/post-already-published")
        );
        assert_eq!(problem.title(), Some("Post already published"));
        assert_eq!(problem.detail(), Some(err.to_string().as_str()));
    }

    #[test]
    fn an_announcement_the_queue_refused_answers_opaquely() {
        let leaky = std::io::Error::other("connect redis://cache.internal:6379 refused");
        let err = PostError::from(QueueError::backend(leaky));

        assert!(err.to_problem().is_none());
        assert_eq!(
            err.to_string(),
            "the post's announcement could not be queued"
        );
        assert!(err.source().is_some());
    }

    #[test]
    fn a_mail_that_could_not_be_written_answers_opaquely() {
        let refused: MailError = "ada".parse::<Mailbox>().expect_err("no address");
        let err = PostError::from(refused);

        assert!(err.to_problem().is_none());
        assert_eq!(err.to_string(), "the post's mail could not be written");
        assert!(err.source().is_some());
    }
}
