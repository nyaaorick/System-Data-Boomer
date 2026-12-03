const { invoke } = window.__TAURI__.core;
const message = document.querySelector('#status');
const account = document.querySelector('#account');
const home = document.querySelector('#home');
const retry = document.querySelector('#retry');

async function update(command) {
  retry.hidden = true;
  account.hidden = true;
  message.textContent = 'Waiting for administrator authorization…';
  try {
    const status = await invoke(command);
    if (status === 'granted') {
      home.textContent = await invoke('cleaner_home');
      account.hidden = false;
      message.textContent = 'Session authorized. Cleanup runs as your macOS user.';
      return;
    }
    message.textContent = status === 'cancelled'
      ? 'Authorization was cancelled.'
      : 'Administrator authorization is required to continue.';
  } catch {
    message.textContent = 'The desktop session could not be opened.';
  }
  retry.hidden = false;
  retry.focus();
}

retry.addEventListener('click', () => update('retry_authorization'));
document.querySelector('#quit').addEventListener('click', () => invoke('quit'));
update('authorization_status');
