"use client"

import { useEffect, useRef, useState } from "react"
import { ArrowLeft, ChevronRight } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { connect } from "./share-api"

type Connection = { origin: string; port?: number }
type Action = "quick" | "local" | "proxy" | "stop"

function arrive(heading: HTMLElement | null) { heading?.focus() }

export function GuestConnection({ onBack }: { onBack: () => void }) {
  const [connection, setConnection] = useState<Connection>()
  const [pending, setPending] = useState<Action>()
  const [error, setError] = useState("")
  const [retry, setRetry] = useState(0)
  const mounted = useRef(false)

  useEffect(() => {
    mounted.current = true
    let current = true
    connect<Connection>({ op: "state" }).then(
      state => { if (current) setConnection(state) },
      err => { if (current) setError(err instanceof Error ? err.message : "Couldn’t check the guest connection.") },
    )
    return () => {
      current = false
      mounted.current = false
    }
  }, [retry])

  async function change(method: Action, origin?: string) {
    setError("")
    setPending(method)
    try {
      const state = await connect<Connection>(method === "stop" ? { op: "stop" } : { op: "start", method, origin })
      if (!mounted.current) return
      if (method === "proxy") setConnection(state)
      else onBack()
    } catch (err) {
      setError(err instanceof Error ? err.message : "Couldn’t change the guest connection. Try again.")
    } finally {
      setPending(undefined)
    }
  }

  const local = connection?.origin.startsWith("http:")
  const busy = !!pending
  return (
    <div className="space-y-4 text-[13px] leading-5 text-muted-foreground">
      <Button type="button" variant="ghost" size="sm" className="-ml-3" disabled={busy} onClick={onBack}>
        <ArrowLeft aria-hidden /> Back to People
      </Button>
      <div className="space-y-1">
        <h3 ref={arrive} tabIndex={-1} className="text-base font-semibold text-foreground">Guest connection</h3>
        <p>Keep Hive running and this machine awake. One guest connection serves all shared folders. Each invite opens just one folder, never your private chat.</p>
      </div>
      {!connection ? (
        error ? (
          <Button type="button" size="sm" variant="outline" onClick={() => { setError(""); setRetry(retry + 1) }}>Try again</Button>
        ) : <p role="status">Checking the connection…</p>
      ) : connection.origin ? (
        <>
          <section className="space-y-2 border-t pt-4">
            <h4 role="status" className="text-sm font-medium text-foreground">{local ? "Preview on this machine only" : "Guest port active"}</h4>
            <p className="anywhere select-all text-foreground">{connection.origin}</p>
            <p>Guest port: <code className="select-all text-foreground">127.0.0.1:{connection.port}</code></p>
            {!local && <p>If you use your own HTTPS proxy, forward only to this guest port, never to the Hive console.</p>}
          </section>
          <section className="space-y-3 border-t pt-4">
            <p>Disconnecting stops guest access to <strong className="font-medium text-foreground">all shared folders</strong>. Members keep their roles.</p>
            <Button type="button" size="sm" variant="destructive" disabled={busy} onClick={() => change("stop")}>
              {busy ? "Disconnecting…" : "Disconnect everyone"}
            </Button>
          </section>
        </>
      ) : (
        <>
          <section className="space-y-2 border-t pt-4">
            <h4 className="text-sm font-medium text-foreground">Temporary HTTPS link</h4>
            <p>Requires <code>cloudflared</code>. Cloudflare handles guest traffic, including shared content. The address changes on restart, so send new invites then.</p>
            <Button type="button" size="sm" disabled={busy} onClick={() => change("quick")}>
              {pending === "quick" ? "Connecting…" : "Connect via Cloudflare"}
            </Button>
          </section>
          <section className="space-y-2 border-t pt-4">
            <h4 className="text-sm font-medium text-foreground">Try it privately</h4>
            <p>Preview links work only in browsers on this machine.</p>
            <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => change("local")}>
              {pending === "local" ? "Starting preview…" : "Start local preview"}
            </Button>
          </section>
          <details className="group border-t pt-4">
            <summary className="flex cursor-pointer list-none items-center gap-1 rounded-sm text-sm font-medium text-foreground focus-visible:ring-2 focus-visible:ring-ring">
              <ChevronRight aria-hidden className="size-4 group-open:rotate-90" /> Use your own HTTPS address
            </summary>
            <form className="mt-2 space-y-2" onSubmit={event => {
              event.preventDefault()
              const origin = new FormData(event.currentTarget).get("origin")
              if (typeof origin === "string") void change("proxy", origin.trim())
            }}>
              <p>Use a dedicated domain. Forward your HTTPS proxy only to the guest port shown after starting, never to the Hive console.</p>
              <Input type="url" name="origin" aria-label="Dedicated HTTPS address" placeholder="https://rooms.example.org" className="text-foreground" autoCapitalize="none" spellCheck={false} disabled={busy} required />
              <Button type="submit" size="sm" variant="outline" disabled={busy}>
                {pending === "proxy" ? "Starting guest port…" : "Start guest port"}
              </Button>
            </form>
          </details>
        </>
      )}
      {error && <p role="alert" className="anywhere text-destructive">{error}</p>}
    </div>
  )
}
