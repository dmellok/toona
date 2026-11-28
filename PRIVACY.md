# Privacy policy

Toona is a desktop app. It works without an account, and what it writes stays on your computer. This page lists every case in which Toona sends something over the network, what is sent, and how to turn it off.

On first run, before anything optional is sent, Toona shows two choices: checking for updates and sharing usage numbers. Both can be changed at any time under Settings.

## What Toona sends without being asked

- **The filament catalogue.** Toona downloads the [Open Filament Database](https://github.com/OpenFilamentCollective/open-filament-database) from GitHub. This is an ordinary download; nothing about you or your filaments is sent. GitHub handles the request under [its own privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- **Filaments Toona lists itself.** A few filaments the database does not have yet are kept by Toona's maintainers. Toona downloads that list from `api.toona.wiki` along with the catalogue. Again it is an ordinary download that sends nothing about you.
- **Shared profiles and ratings, to read them.** When you open a filament's page, Toona asks `api.toona.wiki` for the profiles people have shared for that filament and how they rated it. The request names the filament, your slicer, printer model and nozzle size. If you are not signed in it carries no id and no account; if you are, it carries your session so Toona can show which rating is yours.

## What Toona sends only if you allow it

- **Update checks** (on unless you turn it off). When Toona opens, it asks `api.toona.wiki` whether a newer version exists. The request carries the Toona version and the kind of computer (system and processor). Turn it off under Settings.
- **Usage numbers** (off unless you turn it on). Once a day: the Toona version, system, slicer, printer models, how many filaments were added, and which catalogue products were added since the last time. There is no id and no account, so one install cannot be told from another. The server keeps a count per product. The names of filaments you made yourself are never sent. The first-run sheet and Settings show exactly what would be sent.

## What Toona sends when you sign in

Signing in is optional and only needed to share a profile or rate one. It uses your GitHub account.

- Toona's server receives from GitHub, and keeps: your GitHub account number, username, display name, picture address and the date the account was created. It does not ask for or receive your email address, and it has no access to your repositories.
- The GitHub token is used once, to read those details, and is not kept. The server stores only a scrambled form (a hash) of the session it gives your copy of Toona.
- **A profile you share** is public: its settings, your note, the printer, nozzle and slicer it was made for, and your GitHub username.
- **A filament you offer to everyone.** A filament you add yourself stays on your computer. If you choose "Offer it to everyone", its brand, material, name, colours and temperatures are sent with your account, and a maintainer looks at it before it is listed. Your username is kept with it as its source.
- **A rating you give** records whether it worked, the printer and nozzle, and your account. Other people see the totals.

Sign out at any time from the account menu in Toona.

## What Toona never sends

- Your slicer's files, your own profiles, or the names of filaments you created, unless you choose to share a profile.
- Anything to your Bambu or Orca Cloud account. Toona never signs in to it; your slicer does its own syncing.
- Advertising or tracking identifiers. There are none.

## Where it goes

`api.toona.wiki` runs on Cloudflare. Toona's server does not record your IP address; Cloudflare handles each request under [its privacy policy](https://www.cloudflare.com/privacypolicy/). The data is not sold or passed to anyone else.

## Seeing or removing your data

To have your account, shared profiles or ratings removed, or to ask what is held about you, open an [issue](https://github.com/dmellok/toona/issues) and say which GitHub account is yours. Usage numbers cannot be traced to a person, so there is nothing to remove for those.

## Changes

Changes to this page are recorded in the repository's history. If a change means Toona would send more than you agreed to, Toona asks again before sending it.
