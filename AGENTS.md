# Working rules (humans and agents)

- Tests first. Nothing lands without tests that fail when the code is wrong. Prefer property-based tests where the domain has invariants.
- Every claim in a README, doc or report is either produced by a command the reader can rerun (show the command), cited to a source, or labelled as opinion. Numbers come from runs, not from memory.
- Every generated document carries a `generated_by: <model>` line in its frontmatter or footer.
- No secrets, no personal data, no real company, patient or device data. Examples use fictional data and say so.
- Small commits with clear messages. Do not rewrite history on `main`.
- Keep the public surface small. Prefer a short, correct feature over a long, vague one.
