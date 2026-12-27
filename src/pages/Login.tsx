import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, isLocal, setCsrf, type Session } from "../api";
import { Button, Check, ErrorBox, TextInput } from "../ui";

export default function Login() {
  const qc = useQueryClient();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [remember, setRemember] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const s = await api<Session>("/api/login", { body: { username, password, remember } });
      setCsrf(s.csrf);
      qc.setQueryData(["session"], s);
    } catch (err) {
      setError(err);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex min-h-full items-center justify-center bg-side p-4">
      <form onSubmit={submit} className="w-full max-w-sm rounded-2xl bg-panel p-6 shadow-2xl">
        <div className="mb-5 flex flex-col items-center gap-2">
          <div className="rounded-xl bg-white px-4 py-3">
            <img src="/brand/surratt-logo-primary.png" alt="Surratt Auto Center" className="h-20" />
          </div>
          <h1 className="text-lg font-semibold">Inventory Manager</h1>
        </div>
        <div className="flex flex-col gap-3">
          <TextInput label="Username" value={username} onChange={setUsername} autoComplete="username" autoCapitalize="none" required autoFocus />
          <TextInput label="Password" type="password" value={password} onChange={setPassword} autoComplete="current-password" required />
          <Check label="Keep me signed in on this device" hint="For 30 days. Don't use on shared devices." checked={remember} onChange={setRemember} />
          <ErrorBox error={error} />
          <Button type="submit" variant="primary" busy={busy}>
            Sign in
          </Button>
          {location.protocol === "http:" && !isLocal() && (
            <p className="text-[12px] text-text-2">
              This address isn't encrypted on the Wi-Fi. <a className="font-medium text-accent-ink underline" href="/phone-setup">Set up the secure one</a>
            </p>
          )}
          <p className="text-[12px] text-text-3">Forgot your password? Ask an administrator to reset it in Settings → Users.</p>
        </div>
      </form>
    </div>
  );
}
