import { type FormEvent, useState } from "react";

interface Props {
  server: string;
  token: string;
  /** The Tauri app: no site to fall back on, so the URL is required. */
  native: boolean;
  pending: number;
  onSave: (server: string, token: string) => void;
  onReset: () => void;
  onClose: () => void;
  /** Notifications were just allowed: post the due ones. */
  onNotify: () => void;
}

/**
 * Asks for notifications, which put the due count on the app's icon on
 * Android. In the app only: tauri-plugin-notification stands in for the
 * Web `Notification` API there. Asking needs a tap, so it's a button.
 */
function NotifyRow({ onNotify }: { onNotify: () => void }) {
  const [state, setState] = useState(() =>
    typeof Notification === "undefined" ? "granted" : Notification.permission,
  );
  if (state === "granted") return null;
  if (state === "denied") {
    return <p>Notifications are blocked: allow them in the app's settings to see the due count.</p>;
  }
  return (
    <p>
      <button
        type="button"
        onClick={async () => {
          const answer = await Notification.requestPermission();
          setState(answer);
          if (answer === "granted") onNotify();
        }}
      >
        Show due todos as notifications
      </button>
    </p>
  );
}

/** Where the server is, its token, and a way to start the local copy over. */
export function TokenForm({
  server,
  token,
  native,
  pending,
  onSave,
  onReset,
  onClose,
  onNotify,
}: Props) {
  const [url, setUrl] = useState(server);
  const [value, setValue] = useState(token);
  const [confirming, setConfirming] = useState(false);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onSave(url.trim(), value.trim());
  };
  return (
    <div className="backdrop">
      <form className="dialog" role="dialog" aria-label="Server" onSubmit={submit}>
        <h2>Server</h2>
        <label>
          URL
          <input
            type="url"
            placeholder={native ? "https://todo.example.com" : "this site"}
            required={native}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
          />
        </label>
        <p>
          The bearer token from the server's <code>token_file</code>. It stays on this device.
        </p>
        <label>
          Token
          <input
            type="password"
            autoComplete="off"
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
        </label>
        {native && <NotifyRow onNotify={onNotify} />}
        {confirming && (
          <p className="warning">
            Forget the local copy and fetch everything again?
            {pending > 0 && ` ${pending} change(s) not sent yet will be lost.`}
          </p>
        )}
        <div className="buttons">
          <button
            type="button"
            className="danger"
            onClick={() => (confirming ? onReset() : setConfirming(true))}
          >
            {confirming ? "Yes, forget it" : "Forget local copy"}
          </button>
          <span className="grow" />
          <button type="button" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="primary">
            Save
          </button>
        </div>
      </form>
    </div>
  );
}
