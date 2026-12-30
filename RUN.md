# Verification and release venues

Follow [the runner handoff](docs/OpenAgentInbox-Runner-Handoff-f8c2.md) for the four native targets, required tests, known gate blockers and release controls. The source archive checksums in that document identify the original f8c2 candidate. The Git import additionally includes this guidance, the review, the handoff and historical reference material. SHA256SUMS covers the candidate files only and reflects the retained web/.gitignore rule for generated out/.

Use make review for static review. Use make gate on approved Linux runners. Darwin needs its own reviewed gate. Keep production activation blocked. Never sign or deploy the disposable isolated-fixtures build.

The historical design documents, examples and Python integration are retained for migration review. Their old installer commands, credentials and service assumptions are obsolete. The current route map is ROUTES.md.
