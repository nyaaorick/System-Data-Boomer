use crate::session::{AuthorizationError, Session, Status};
use nix::unistd::{Uid, User};
use security_framework::authorization::{Authorization, AuthorizationItemSetBuilder, Flags};
use security_framework_sys::authorization::errAuthorizationCanceled;
use std::error::Error;
use std::path::PathBuf;
use tauri::{Manager, State};

fn login_home() -> Result<PathBuf, Box<dyn Error>> {
    let uid = Uid::current();
    if uid.is_root() || uid != Uid::effective() {
        return Err("Launch System Data Boomer as your regular macOS user.".into());
    }
    let user = User::from_uid(uid)?.ok_or("The launching user's account could not be found.")?;
    if !user.dir.is_absolute() || user.dir.parent().is_none() {
        return Err("The launching user's home directory is invalid.".into());
    }
    Ok(user.dir)
}

fn request_admin() -> Result<(), AuthorizationError> {
    let rights = AuthorizationItemSetBuilder::new()
        .add_right("system.privilege.admin")
        .map_err(|_| AuthorizationError::Failed)?
        .build();
    let environment = AuthorizationItemSetBuilder::new()
        .add_string("prompt", "Authorize this System Data Boomer session.")
        .map_err(|_| AuthorizationError::Failed)?
        .build();
    let authorization = Authorization::new(
        Some(rights),
        Some(environment),
        Flags::INTERACTION_ALLOWED | Flags::EXTEND_RIGHTS,
    )
    .map_err(|error| match error.code() {
        errAuthorizationCanceled => AuthorizationError::Cancelled,
        _ => AuthorizationError::Failed,
    })?;
    // The host only needs the session decision. Keep no reusable privileged handle.
    authorization.destroy_rights();
    Ok(())
}

#[tauri::command]
fn authorization_status(session: State<'_, Session>) -> Status {
    session.status()
}

#[tauri::command]
async fn retry_authorization(app: tauri::AppHandle) -> Result<Status, &'static str> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Session>().authorize(request_admin))
        .await
        .map_err(|_| "The authorization request could not be completed.")
}

#[tauri::command]
fn cleaner_home(session: State<'_, Session>) -> Result<PathBuf, &'static str> {
    session.authorized_home().map(PathBuf::from)
}

#[tauri::command]
fn quit(app: tauri::AppHandle, session: State<'_, Session>) {
    session.quit();
    app.exit(0);
}

pub fn run() -> Result<(), Box<dyn Error>> {
    let session = Session::new(login_home()?);
    session.authorize(request_admin);
    tauri::Builder::default()
        .manage(session)
        .invoke_handler(tauri::generate_handler![
            authorization_status,
            retry_authorization,
            cleaner_home,
            quit
        ])
        .run(tauri::generate_context!())?;
    Ok(())
}
