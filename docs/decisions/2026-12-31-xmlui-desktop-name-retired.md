# The `xmlui-desktop` name is fully retired in 1.0

Status: decided 2026-12-31

**Question:** Bram was called `xmlui-desktop` until May 2026 and still accepts the old name in many places. Is the transition period over?

**Decision:** yes, everywhere: the settings file, Setup's markers, environment variables, installers and saved keys. History keeps the name (`docs/history/`, commit messages, older notes).

<details>
<summary><b>Evidence</b></summary>

- Jon, 2026-12-31, session `a88d1448`: "yes let's fully retire xmiui desktop".
- Worklist item `retire-xmlui-desktop-name`, which lists every place and what someone with old files sees.
- `build.yml` stamps the version into `install.sh` by matching the old nested form, so both change together.
</details>

<details>
<summary><b>Alternatives</b></summary>

- **Keep the aliases for one more transition period,** as `docs/releasing.md` had it. Rejected: that period had no end date.
</details>
