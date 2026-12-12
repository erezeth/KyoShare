# SDD ledger — plan: docs/superpowers/plans/2026-12-12-rust-gui-portable.md

Pre-flight: Task3 consumes Task1 validate + Task2 registry/transfers signatures; Task4 consumes Task3 serve/ServerStatus. No conflicts after builder-check rulings in spec.
Ruling: implement in-place on main, no per-task commits — user approved implementation in this repo/session, no commit requested; cost: review by diff not commit range.
Task 1: complete (logic 10/10)
Task 2: complete (logic 10/10)
Task 3: complete (ws 3/3)
Task 4: complete (exe 5.4MB launch smoke)
Task 5: complete (README + .gitignore)
Final review: Critical finish-owner, Important GUI races/repaint, origin 4403, max-clients atomic, missing tests -> fix pass. Scalar target coercion: ruling stands (Node sanitizeId String(value) converts too, security.js:50).
Final: minor (deferred): /qr Host-header URL; /healthz no-cache header; sweep file-cancel missing from; from:"" vs null; UTF-16 vs char slicing; sanitize_file_name trailing slash; Bearer whitespace; limiter unbounded keys; remembered-name arbitrary eviction; 404/405 security headers; ACCESS_TOKEN byte-vs-char length; sweep task detached.
Final: fixed finish-owner Critical + deadlock (MutexGuard across match) — non_owner_cannot_chunk_or_finish RED->GREEN; origin 4403 — disallowed_origin_closed_4403 RED->GREEN; atomic try_add; GUI starting/stopping/run_id guards + repaint; targeted isolation test added. Suite: logic 10/10, ws 6/6. Release exe 5.5MB launch smoke ok.
Final: Ruling: scalar target coercion stands — Node sanitizeId does String(value) (security.js:50), reviewer parity claim incorrect; cost if wrong: numeric targets accepted as IDs like Node.
