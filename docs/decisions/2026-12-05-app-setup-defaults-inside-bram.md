# Setting up a repo's app turns on "Show the app inside Bram" for this computer

Status: decided 2026-12-05 · revisit when a fresh demo shows the setup agent doesn't turn it on by itself, or when Bram's own default for `ui.showTargetApp` changes

**Question:** When the agent sets up a repo's app (the Transcript's **Set up my app** row), where does the app show by default: inside Bram, beside the pane, or in the user's browser?

**Decision:** Inside Bram. Applying the setup item includes turning on **Show the app inside Bram** for this computer: `ui.showTargetApp: true` in `.bram/settings.json`, written through `POST /__settings`, the route the Settings switch uses. The setting is personal, so it's applied with the item but isn't part of its commit. The agent skips this step only when the user asked for the browser, or already chose. **"Already chose" means the key is present in `.bram/settings.json`.**

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-05 21:54Z, feedback `1796507672114` on `first-launch-offers-app-setup`: "the default setup should be bram-internal app. redo and we'll check from scratch."
- `81d59744` shipped it, in `app/__shell/reference/environment.md` §Setting up the target app. Step 3 has the setup draft's `# After` name both steps, because whoever applies the item reads the draft, not the recipe. Step 5 is the settings write.
- Bram's own default stays off: `fc2405d7` made `showTargetApp` default to false, and `89e0d6cd` (Jon, 2026-12-04: with Open the app at launch off, it "should default to not opening internally") kept Off meaning no app at launch. This note doesn't change that default. It decides what the setup flow chooses for the user.
- "Already chose" needed pinning down. `GET /__settings` reports the default `false` as if it were a choice. The demo agent in `~/bram-appsetup-demo4` read it that way and skipped the step. The recipe now says to read the file.
- Not yet seen: a fresh demo folder where the agent turns the setting on by itself after that fix.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **A committed `ui` block in `.bram.json`.** `ui` isn't a team key, so it trips the "tracked .bram.json differs" note, and it would impose one person's display choice on everyone who clones the repo.
- **`launch.appFirst`.** It shows the app, but it also hides Bram at launch.
- **Leave it in the browser (Bram's default).** Jon chose inside Bram for setup, so the user sees the app working beside the agent right after setup. Settings switches it back.
</details>

**Revisit when:** a fresh demo shows the agent not turning the setting on by itself, or Bram's own default for `ui.showTargetApp` changes.
