import { useEffect, useRef, useState } from "react";
import { ArrowCircleUp, CheckCircle, CloudArrowUp, GithubLogo, Warning } from "@phosphor-icons/react";
import { found, searchWords } from "./match";
import { api, type Backup, type Card, type OwnFilament, type Prefs, type Shared, type Update, type User } from "./api";
import { AddFilament } from "./AddFilament";
import { Tree, versionNodes } from "./Tree";
import { swatchStyle } from "./colour";
import { setTheme, storedTheme, type Theme } from "./theme";

export type Sheet =
  | { kind: "running"; retry: () => void }
  | { kind: "sync"; confirm: (dontAsk: boolean) => void }
  | { kind: "added"; alias: string; colourName: string; hex: string | null; backup: string | null }
  | { kind: "fixed"; names: string[] }
  | {
      kind: "confirm-remove";
      label: string;
      own?: boolean;
      synced?: boolean;
      confirm: () => void;
      /** Offered for a filament with several nozzles: take out only the profile shown. */
      one?: { nozzles: string; confirm: () => void };
    }
  | { kind: "removed"; label: string; stillInCloud: boolean; undo?: (() => void) | null }
  | { kind: "backups"; backups: Backup[]; restore: (backup: Backup) => void }
  | { kind: "confirm-restore"; backup: Backup; confirm: () => void }
  | { kind: "restored"; undo: () => void }
  | { kind: "exported"; files: string[] }
  | { kind: "sign-in"; code: string; cancel: () => void }
  | { kind: "account"; user: User; signOut: () => void }
  | { kind: "share"; label: string; changes: number; isEdit: boolean; confirm: (note: string) => void }
  | { kind: "shared"; label: string }
  | { kind: "link"; label: string; items: Card[]; likely: Card[]; current: string | null; pick: (key: string | null) => void }
  | { kind: "tree"; versions: Shared[]; current: number }
  | { kind: "saved"; label: string; changes: number; backup: string | null }
  | { kind: "prefs"; first: boolean; review?: boolean; prefs: Prefs; save: (updates: boolean, usage: boolean) => void; check: (() => void) | null; backups: (() => void) | null }
  | { kind: "update"; update: Update; install: () => void }
  | { kind: "updating"; version: string }
  | { kind: "current"; version: string }
  | { kind: "find-slicer"; name: string; folder: string; found: boolean; choose: () => void; reset: (() => void) | null }
  | { kind: "add-filament"; materials: string[]; start: string; save: (filament: OwnFilament) => Promise<void> }
  | { kind: "suggested"; label: string; state: string }
  | { kind: "remove-own"; label: string; confirm: () => void }
  | { kind: "error"; message: string };

interface Props {
  sheet: Sheet | null;
  studioName: string;
  /** The slicer's id; its wording differs where the slicers do. */
  slicerId: string;
  close: () => void;
}

/** A time as people say it, such as "28 Nov, 09:15". */
function when(taken: string): string {
  const date = new Date(taken);
  if (Number.isNaN(date.getTime())) return "at an unknown time";
  return date.toLocaleString(undefined, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

function size(bytes: number): string {
  return bytes < 1_000_000 ? `${Math.max(1, Math.round(bytes / 1000))} KB` : `${(bytes / 1_000_000).toFixed(1)} MB`;
}

export function Sheets({ sheet, studioName, slicerId, close }: Props) {
  const prusa = slicerId.startsWith("prusa-slicer");
  const prusa3 = slicerId === "prusa-slicer-3";
  // The account a slicer syncs filaments with.
  const account = { "orca-slicer": "Orca Cloud", "creality-print": "Creality Cloud", "flash-studio": "Flashforge" }[slicerId] ?? "Bambu";
  const [dontAsk, setDontAsk] = useState(false);
  const [note, setNote] = useState("");
  const [query, setQuery] = useState("");
  const [updates, setUpdates] = useState(true);
  const [usage, setUsage] = useState(false);
  const [theme, pickTheme] = useState<Theme>(storedTheme);
  const [progress, setProgress] = useState<number | null>(null);

  // Fields start empty for each sheet that opens, and only then: the app re-renders
  // every few seconds while a sheet is up, which must not wipe what was typed.
  useEffect(() => {
    setDontAsk(false);
    setNote("");
    setQuery("");
    // First run: update checks start on, usage numbers start off. Later: as they were left.
    setUpdates(sheet?.kind === "prefs" && !sheet.first ? sheet.prefs.updates : true);
    setUsage(sheet?.kind === "prefs" && !sheet.first ? sheet.prefs.usage : false);
    setProgress(null);
  }, [sheet]);

  const updating = sheet?.kind === "updating";
  useEffect(() => {
    if (!updating) return;
    return api.onUpdateProgress((done, total) => setProgress(total ? Math.min(100, Math.round((100 * done) / total)) : null));
  }, [updating]);

  const closeRef = useRef(close);
  closeRef.current = close;
  const isOpen = sheet !== null;
  useEffect(() => {
    if (!isOpen) return;
    const onKey = (event: KeyboardEvent) => event.key === "Escape" && !updating && closeRef.current();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isOpen, updating]);

  if (!sheet) return null;

  const where = prusa ? (
    <ol className="steps">
      <li>
        <span className="mono">01</span>
        <span>{prusa3 ? "The list of filaments, among your own." : "The filament dropdown, under User presets."}</span>
      </li>
    </ol>
  ) : (
    <ol className="steps">
      <li>
        <span className="mono">01</span>
        <span>The filament dropdown, under Custom.</span>
      </li>
      <li>
        <span className="mono">02</span>
        <span>An AMS slot's filament list, on the Device tab.</span>
      </li>
    </ol>
  );

  let body: React.ReactNode;
  let className = "sheet";

  switch (sheet.kind) {
    case "running":
      body = (
        <>
          <div className="warn-icon">
            <Warning size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">Quit {studioName} first</h2>
          <p>Filaments can't be changed while {studioName} is open. Quit it, then try again.</p>
          <div className="sheet-buttons">
            <button type="button" onClick={close}>
              Cancel
            </button>
            <button type="button" className="go" autoFocus onClick={sheet.retry}>
              Try again
            </button>
          </div>
        </>
      );
      break;

    case "sync":
      body = (
        <>
          <div>
            <CloudArrowUp size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">{studioName} will sync this filament</h2>
          <p>
            Toona only saves the profile on this computer. It never signs in to your {account} account or sends
            anything to it.
          </p>
          <p>
            {studioName} itself uploads new filaments to {account === "Bambu" ? "Bambu Cloud" : account} the next time it opens, the same as ones you
            create there. To remove one for good later, delete it in {studioName}.
          </p>
          <label className="check">
            <input type="checkbox" checked={dontAsk} onChange={(event) => setDontAsk(event.target.checked)} />
            <span>Don't ask again</span>
          </label>
          <div className="sheet-buttons">
            <button type="button" onClick={close}>
              Cancel
            </button>
            <button type="button" className="go" autoFocus onClick={() => sheet.confirm(dontAsk)}>
              Continue
            </button>
          </div>
        </>
      );
      break;

    case "added":
      className = "sheet done";
      body = (
        <>
          <div className="done-swatch" style={swatchStyle(sheet.hex)}>
            <span>{sheet.colourName}</span>
            <CheckCircle size={28} aria-hidden />
          </div>
          <div className="done-body">
            <h2 id="sheet-title">Added to {studioName}</h2>
            <p>
              Open {studioName} and look for <strong>{sheet.alias}</strong> {prusa ? "here." : "in two places."}
            </p>
            {where}
            {sheet.backup && <div className="fine selectable">Backup: {sheet.backup}</div>}
            <div className="sheet-buttons">
              <button type="button" className="go" autoFocus onClick={close}>
                Done
              </button>
            </div>
          </div>
        </>
      );
      break;

    case "fixed":
      body = (
        <>
          <div>
            <CheckCircle size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">
            {sheet.names.length === 1 ? "AMS-ready copy made" : `${sheet.names.length} AMS-ready copies made`}
          </h2>
          <p>Open {studioName} and look for them in two places. Once they work, delete the originals there.</p>
          {where}
          <div className="fine selectable">{sheet.names.join("\n")}</div>
          <div className="sheet-buttons">
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "confirm-remove":
      body = (
        <>
          <h2 id="sheet-title">{sheet.own ? "Delete" : "Remove"} from {studioName}?</h2>
          {sheet.own ? (
            <p>
              <strong>{sheet.label}</strong> will be deleted from {studioName}'s folder. That includes what you made
              in {studioName} yourself, which Toona has no other copy of. A backup is made first, so it can be undone.
            </p>
          ) : (
            <p>
              <strong>{sheet.label}</strong> will be taken out of {studioName}'s folder. A backup is made first.
            </p>
          )}
          {sheet.synced && (
            <p>
              Your {account} account holds a copy, so {studioName}'s next sync will bring it back. To be rid of it for
              good, delete it inside {studioName} instead.
            </p>
          )}
          {sheet.one && <p>Or take out only the {sheet.one.nozzles} profile, and keep the other nozzles.</p>}
          <div className="sheet-buttons">
            <button type="button" autoFocus onClick={close}>
              Cancel
            </button>
            {sheet.one && (
              <button type="button" className="secondary" onClick={sheet.one.confirm}>
                Only {sheet.one.nozzles}
              </button>
            )}
            <button type="button" className="go" onClick={sheet.confirm}>
              {sheet.one ? `${sheet.own ? "Delete" : "Remove"} all` : sheet.own ? "Delete" : "Remove"}
            </button>
          </div>
        </>
      );
      break;

    case "removed":
      body = (
        <>
          <h2 id="sheet-title">Removed</h2>
          <p>
            <strong>{sheet.label}</strong>: taken out of {studioName}'s folder.
          </p>
          {sheet.stillInCloud && (
            <p>
              Your {account} account still holds a copy, so {studioName}'s next sync will bring it back. To be rid of it
              for good, delete it inside {studioName}.
            </p>
          )}
          <div className="sheet-buttons">
            {sheet.undo && (
              <button type="button" onClick={sheet.undo}>
                Undo
              </button>
            )}
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "add-filament":
      body = <AddFilament materials={sheet.materials} start={sheet.start} save={sheet.save} close={close} />;
      break;

    case "suggested":
      body = (
        <>
          <div className="ok-icon">
            <CheckCircle size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">{sheet.state === "listed" ? "Already listed" : "Thanks, it's been sent"}</h2>
          <p>
            {sheet.state === "listed"
              ? `${sheet.label} is in Toona's list already. It will show for everyone the next time their catalogue refreshes.`
              : `${sheet.label} is waiting for one of Toona's maintainers to look it over. Once listed, everyone gets it. Yours keeps working in the meantime.`}
          </p>
          <div className="sheet-buttons">
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "remove-own":
      body = (
        <>
          <h2 id="sheet-title">Remove the filament you added?</h2>
          <p>
            <strong>{sheet.label}</strong> will leave Toona's list on this computer. Profiles you already added to{" "}
            {studioName} from it stay there.
          </p>
          <div className="sheet-buttons">
            <button type="button" autoFocus onClick={close}>
              Cancel
            </button>
            <button type="button" className="go" onClick={sheet.confirm}>
              Remove
            </button>
          </div>
        </>
      );
      break;

    case "find-slicer":
      body = (
        <>
          <h2 id="sheet-title">{sheet.found ? `${sheet.name}'s settings folder` : `Where does ${sheet.name} keep its settings?`}</h2>
          {sheet.found ? (
            <p>Toona is working with the settings in this folder.</p>
          ) : (
            <p>
              Toona looked in this folder and didn't find {sheet.name}'s settings. If it is installed, it keeps them
              somewhere else, as a portable copy does.
            </p>
          )}
          <div className="fine selectable">{sheet.folder}</div>
          <p>
            To find the right folder, open {sheet.name} and choose Help, Show Configuration Folder. Then choose that
            folder here.
          </p>
          <div className="sheet-buttons">
            {sheet.reset && (
              <button type="button" onClick={sheet.reset}>
                Use the usual place
              </button>
            )}
            <button type="button" onClick={close}>
              Cancel
            </button>
            <button type="button" className="go" autoFocus onClick={sheet.choose}>
              Choose folder
            </button>
          </div>
        </>
      );
      break;

    case "exported":
      body = (
        <>
          <h2 id="sheet-title">Bundle saved</h2>
          {prusa3 ? (
            <p>
              {studioName} keeps each filament as a file. Put this one in its settings folder, under presets, user,
              and the folders for your printer's maker. Adding directly does that for you.
            </p>
          ) : prusa ? (
            <p>In {studioName}, choose File, Import, Import Config Bundle and pick the file.</p>
          ) : (
            <p>
              In {studioName}, choose File, Import, Import Configs and pick the file. Imported profiles don't show in
              the AMS list; adding directly does.
            </p>
          )}
          <div className="fine selectable">{sheet.files.join("\n")}</div>
          <div className="sheet-buttons">
            <button type="button" onClick={() => void api.reveal(sheet.files[0])}>
              Show in folder
            </button>
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "sign-in":
      body = (
        <>
          <h2 id="sheet-title">Sign in with GitHub</h2>
          <p>Enter this code on GitHub. Toona reads only your public profile: your name, picture and when you joined.</p>
          <div className="sign-in-code mono selectable">{sheet.code}</div>
          <p className="muted">Waiting for you to approve it on GitHub…</p>
          <div className="sheet-buttons">
            <button type="button" onClick={sheet.cancel}>
              Cancel
            </button>
            <button type="button" className="go" autoFocus onClick={() => void api.openSignInPage()}>
              <GithubLogo size={18} aria-hidden /> Open GitHub
            </button>
          </div>
        </>
      );
      break;

    case "account":
      body = (
        <>
          <h2 id="sheet-title">Signed in as @{sheet.user.handle}</h2>
          <p>Profiles you share and your "it worked" answers show this name.</p>
          <div className="sheet-buttons">
            <button type="button" onClick={sheet.signOut}>
              Sign out
            </button>
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "share":
      body = (
        <>
          <h2 id="sheet-title">Share {sheet.label}?</h2>
          <p>
            {sheet.isEdit ? "This is shared as an edit of the profile it was made from. " : ""}
            {sheet.changes === 1 ? "Its 1 changed setting" : `Its ${sheet.changes} changed settings`} will be public
            under your GitHub name, along with your printer model and nozzle size. The colour and any G-code are not
            shared.
          </p>
          <label className="note-field">
            <span>What did you change, and why? (optional)</span>
            <textarea value={note} maxLength={500} rows={3} onChange={(event) => setNote(event.target.value)} />
          </label>
          <div className="sheet-buttons">
            <button type="button" onClick={close}>
              Cancel
            </button>
            <button type="button" className="go" onClick={() => sheet.confirm(note)}>
              Share
            </button>
          </div>
        </>
      );
      break;

    case "shared":
      body = (
        <>
          <div className="ok-icon">
            <CheckCircle size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">Shared</h2>
          <p>{sheet.label} is now listed for others with the same printer and nozzle.</p>
          <div className="sheet-buttons">
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "backups":
      className = "sheet roomy";
      body = (
        <>
          <h2 id="sheet-title">Backups</h2>
          <p>
            Before Toona changes anything, it copies {studioName}'s whole {prusa3 ? "user presets" : prusa ? "filament" : "user"} folder. Restoring one puts every
            profile back as it was then, yours included. How things are now is backed up first, so a restore can be
            undone too.
          </p>
          <ul className="backup-list">
            {sheet.backups.map((backup) => (
              <li key={backup.path}>
                <span>
                  <strong>{backup.note || "Backup"}</strong>
                  <span className="muted">
                    {when(backup.taken)} · {size(backup.bytes)}
                  </span>
                </span>
                <button type="button" className="pill-button outline" onClick={() => sheet.restore(backup)}>
                  Restore
                </button>
              </li>
            ))}
            {sheet.backups.length === 0 && <li className="muted">No backups yet. One is made the first time Toona changes something.</li>}
          </ul>
          <div className="sheet-buttons">
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "confirm-restore":
      body = (
        <>
          <h2 id="sheet-title">Restore this backup?</h2>
          <p>
            {studioName}'s profiles go back to how they were <strong>{when(sheet.backup.taken)}</strong>
            {sheet.backup.note ? `, ${sheet.backup.note.charAt(0).toLowerCase()}${sheet.backup.note.slice(1)}` : ""}.
            Anything added or changed since then, in Toona or in {studioName}, is undone.
          </p>
          <p>How things are now is backed up first. If {studioName} syncs with your {account} account, the next sync may change some profiles again.</p>
          <div className="sheet-buttons">
            <button type="button" autoFocus onClick={close}>
              Cancel
            </button>
            <button type="button" className="go" onClick={sheet.confirm}>
              Restore
            </button>
          </div>
        </>
      );
      break;

    case "restored":
      body = (
        <>
          <h2 id="sheet-title">Restored</h2>
          <p>{studioName}'s profiles are back as they were in that backup.</p>
          <div className="sheet-buttons">
            <button type="button" onClick={sheet.undo}>
              Undo
            </button>
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "link": {
      const words = searchWords(query);
      // Before anything is typed, the products the name suggests come first.
      const likely = words.length ? [] : sheet.likely;
      const matches = [
        ...likely,
        ...sheet.items.filter((item) => {
          return !likely.includes(item) && found(words, [item.brand, item.name, item.material]);
        }),
      ].slice(0, 40);
      body = (
        <>
          <h2 id="sheet-title">Link {sheet.label} to a product</h2>
          <p>
            Pick the filament this really is. Toona then compares yours with the settings it would use for that
            product, so you can see what you tuned and share it. Your filament is not changed.
          </p>
          <input
            className="link-search"
            type="search"
            placeholder="Search brand, name or material"
            aria-label="Search products"
            autoFocus
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
          <ul className="link-list">
            {matches.map((item) => (
              <li key={item.key}>
                <button type="button" aria-pressed={item.key === sheet.current} onClick={() => sheet.pick(item.key)}>
                  <span>
                    {item.brand} {item.name}
                  </span>
                  {likely.includes(item) && <span className="likely">Likely</span>}
                  <span className="mono">{item.material}</span>
                </button>
              </li>
            ))}
            {matches.length === 0 && <li className="muted">No product matches.</li>}
          </ul>
          <div className="sheet-buttons">
            {sheet.current && (
              <button type="button" onClick={() => sheet.pick(null)}>
                Unlink
              </button>
            )}
            <button type="button" onClick={close}>
              Cancel
            </button>
          </div>
        </>
      );
      break;
    }

    case "tree":
      className = "sheet wide";
      body = (
        <>
          <h2 id="sheet-title">History</h2>
          <p>Each edit sits to the right of the version it was made from. The dark line leads to the one you picked.</p>
          <Tree nodes={versionNodes(sheet.versions)} start={`v${sheet.current}`} />
          <div className="sheet-buttons">
            <button type="button" className="go" onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "saved":
      body = (
        <>
          <div className="ok-icon">
            <CheckCircle size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">Saved</h2>
          <p>
            {sheet.changes === 1 ? "1 setting" : `${sheet.changes} settings`} of <strong>{sheet.label}</strong> changed.
            Open {studioName} to use it.
          </p>
          {sheet.backup && <div className="fine selectable">Backup: {sheet.backup}</div>}
          <div className="sheet-buttons">
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "prefs":
      className = "sheet roomy";
      body = (
        <>
          <h2 id="sheet-title">{sheet.first ? "Two choices before you start" : sheet.review ? "A small ask" : "Settings"}</h2>
          {sheet.first && <p>Toona works the same whichever you pick, and you can change both later under Settings.</p>}
          {sheet.review && (
            <p>
              Thanks for sharing usage numbers. It really does help. Would you let them include which catalogue
              filaments you add as well? Knowing which brands people use shows where to put the work, and it is what
              lets Toona ask those makers for better settings. It is your call: nothing new is sent unless you save
              with the switch on.
            </p>
          )}
          <button type="button" className="setting switch" role="switch" aria-checked={updates} onClick={() => setUpdates(!updates)}>
            <span>
              <strong>Check for updates</strong>
              <span>
                When Toona opens, it asks api.toona.wiki whether there is a newer version. Nothing installs until you
                say so.
              </span>
            </span>
            <span className="switch-track" aria-hidden>
              <span className="switch-thumb" />
            </span>
          </button>
          <button type="button" className="setting switch" role="switch" aria-checked={usage} onClick={() => setUsage(!usage)}>
            <span>
              <strong>Share usage numbers</strong>
              <span>
                A free way to support the project. Once a day, Toona says which version, system, slicer and printer
                models are in use, and which catalogue filaments you added, so the work goes where people need it.
                No account, no id, and never the names of filaments you made yourself or anything in your files.
              </span>
            </span>
            <span className="switch-track" aria-hidden>
              <span className="switch-thumb" />
            </span>
          </button>
          {!sheet.first && !sheet.review && (
            <div className="setting">
              <span>
                <strong>Appearance</strong>
                <span>Light or dark, or whichever your system is in.</span>
              </span>
              <div className="segmented" role="group" aria-label="Appearance">
                {(["system", "light", "dark"] as const).map((choice) => (
                  <button
                    key={choice}
                    type="button"
                    aria-pressed={theme === choice}
                    onClick={() => {
                      pickTheme(choice);
                      setTheme(choice);
                    }}
                  >
                    {choice === "system" ? "System" : choice === "light" ? "Light" : "Dark"}
                  </button>
                ))}
              </div>
            </div>
          )}
          <details className="sent">
            <summary>See exactly what would be sent</summary>
            <pre className="selectable">{JSON.stringify(sheet.prefs.report, null, 2)}</pre>
            <p>
              "first", "new_week" and "new_month" say whether this is the first time this copy checked in at all, this
              week and this month. That is how installs are counted without giving each one an id. "products" lists
              what was added since the last check-in; each is sent once, and the server only keeps a count per
              product.
            </p>
          </details>
          {!sheet.first && (
            <div className="about">
              <span className="mono">Toona {sheet.prefs.version}</span>
              <span className="about-buttons">
                {sheet.backups && (
                  <button type="button" className="pill-button outline" onClick={sheet.backups}>
                    Backups
                  </button>
                )}
                {sheet.check && (
                  <button type="button" className="pill-button outline" onClick={sheet.check}>
                    Check now
                  </button>
                )}
              </span>
            </div>
          )}
          <div className="sheet-buttons">
            {!sheet.first && (
              <button type="button" onClick={close}>
                Cancel
              </button>
            )}
            <button type="button" className="go" autoFocus onClick={() => sheet.save(updates, usage)}>
              {sheet.first ? "Continue" : "Save"}
            </button>
          </div>
        </>
      );
      break;

    case "update":
      body = (
        <>
          <div>
            <ArrowCircleUp size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">Toona {sheet.update.version} is ready</h2>
          {sheet.update.notes ? <p className="notes selectable">{sheet.update.notes}</p> : <p>A newer version of Toona is available.</p>}
          <p>Installing takes a moment and reopens Toona. Your filaments and settings stay as they are.</p>
          <div className="sheet-buttons">
            <button type="button" onClick={close}>
              Later
            </button>
            <button type="button" className="go" autoFocus onClick={sheet.install}>
              Install and reopen
            </button>
          </div>
        </>
      );
      break;

    case "updating":
      body = (
        <>
          <h2 id="sheet-title">Installing Toona {sheet.version}</h2>
          <p>{progress === null ? "Downloading…" : `Downloading… ${progress}%`} Toona reopens by itself when it's done.</p>
          <div
            className={progress === null ? "progress waiting" : "progress"}
            role="progressbar"
            aria-label="Download"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={progress ?? undefined}
          >
            <span style={{ width: `${progress ?? 100}%` }} />
          </div>
        </>
      );
      break;

    case "current":
      body = (
        <>
          <div className="ok-icon">
            <CheckCircle size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">You have the newest version</h2>
          <p>
            Toona <span className="mono">{sheet.version}</span> is the latest there is.
          </p>
          <div className="sheet-buttons">
            <button type="button" className="go" autoFocus onClick={close}>
              Done
            </button>
          </div>
        </>
      );
      break;

    case "error":
      body = (
        <>
          <div className="warn-icon">
            <Warning size={32} aria-hidden />
          </div>
          <h2 id="sheet-title">That didn't work</h2>
          <p className="selectable">{sheet.message}</p>
          <div className="sheet-buttons">
            <button type="button" className="go" autoFocus onClick={close}>
              Close
            </button>
          </div>
        </>
      );
      break;
  }

  return (
    <div className="scrim" onClick={(event) => event.target === event.currentTarget && !updating && close()}>
      <div className={className} role="dialog" aria-modal="true" aria-labelledby="sheet-title">
        {body}
      </div>
    </div>
  );
}
