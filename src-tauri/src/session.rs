use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Locked,
    Prompting,
    Granted,
    Cancelled,
    Failed,
    Quit,
}

pub enum AuthorizationError {
    Cancelled,
    Failed,
}

pub struct Session {
    home: PathBuf,
    status: Mutex<Status>,
    #[cfg(unix)]
    cleaner: Mutex<cleaner_core::CleanerSession>,
}

impl Session {
    pub fn new(home: PathBuf) -> Self {
        Self {
            #[cfg(unix)]
            cleaner: Mutex::new(cleaner_core::CleanerSession::new(
                cleaner_core::CleanerContext::macos(&home),
            )),
            home,
            status: Mutex::new(Status::Locked),
        }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }

    pub fn authorize(&self, prompt: impl FnOnce() -> Result<(), AuthorizationError>) -> Status {
        {
            let mut status = self.status.lock().unwrap();
            match *status {
                Status::Locked | Status::Cancelled | Status::Failed => *status = Status::Prompting,
                other => return other,
            }
        }
        let result = prompt();
        let mut status = self.status.lock().unwrap();
        if *status == Status::Prompting {
            *status = match result {
                Ok(()) => Status::Granted,
                Err(AuthorizationError::Cancelled) => Status::Cancelled,
                Err(AuthorizationError::Failed) => Status::Failed,
            };
        }
        *status
    }

    // Cleaner commands obtain the original user's home exclusively through this gate.
    pub fn authorized_home(&self) -> Result<&Path, &'static str> {
        match self.status() {
            Status::Granted => Ok(&self.home),
            _ => Err("Administrator authorization is required."),
        }
    }

    #[cfg(unix)]
    pub fn with_cleaner<T>(
        &self,
        operation: impl FnOnce(&mut cleaner_core::CleanerSession) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut cleaner = self
            .cleaner
            .lock()
            .map_err(|_| "The cleaner session stopped.")?;
        self.authorized_home()?;
        operation(&mut cleaner)
    }

    pub fn quit(&self) {
        *self.status.lock().unwrap() = Status::Quit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_and_failure_stay_locked_until_retry_grants_access() {
        let home = PathBuf::from("/Users/cleaner");
        let session = Session::new(home.clone());
        assert!(session.authorized_home().is_err());
        assert_eq!(
            session.authorize(|| Err(AuthorizationError::Cancelled)),
            Status::Cancelled
        );
        assert!(session.authorized_home().is_err());
        assert_eq!(
            session.authorize(|| Err(AuthorizationError::Failed)),
            Status::Failed
        );
        assert!(session.authorized_home().is_err());
        assert_eq!(session.authorize(|| Ok(())), Status::Granted);
        assert_eq!(session.authorized_home(), Ok(home.as_path()));
        assert_eq!(
            session.authorize(|| panic!("duplicate prompt")),
            Status::Granted
        );
        session.quit();
        assert!(session.authorized_home().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn cleaner_operations_require_an_active_grant() {
        let home = PathBuf::from("/Users/cleaner");
        let session = Session::new(home.clone());
        assert!(session.with_cleaner::<()>(|_| panic!("locked")).is_err());
        session.authorize(|| Ok(()));
        assert_eq!(
            session.with_cleaner(|core| Ok(core.context().user_home.clone())),
            Ok(home)
        );
        session.quit();
        assert!(session.with_cleaner::<()>(|_| panic!("quit")).is_err());
    }

    #[test]
    fn quit_during_prompt_prevents_a_late_grant() {
        let session = Session::new("/Users/cleaner".into());
        let status = session.authorize(|| {
            assert!(session.authorized_home().is_err());
            assert_eq!(
                session.authorize(|| panic!("overlapping prompt")),
                Status::Prompting
            );
            session.quit();
            Ok(())
        });
        assert_eq!(status, Status::Quit);
        assert!(session.authorized_home().is_err());
        assert_eq!(
            session.authorize(|| panic!("prompt after quit")),
            Status::Quit
        );
    }
}
