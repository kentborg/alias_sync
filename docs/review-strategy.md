# Code Review Strategy

## The Problem

This codebase was implemented by Claude Code sessions working from specs that
were also co-authored with Claude. A human implementer would have pushed back
on spec problems — ambiguities, contradictions, impractical requirements. Claude
instances did not. They silently resolved ambiguities, picked interpretations,
and moved on.

This means the review needs to look not just at code quality, but at the
seams between specs and implementation where problems are hiding.

## Timing: Review in Two Stages

A full review now would be premature — Phase 3 (the core application logic)
hasn't been written yet, and some foundation code may change when it's actually
used. But Phase 3 is where specs start talking to each other: alias-file
implements sync-protocol's traits, email_format feeds application logic,
installation sets up what the daemon expects. Cross-spec contradictions
discovered during Phase 3 would waste real work.

**Stage A (now, before Phase 3):** Spec consistency check. Cheap, fast, focused
on catching contradictions between Phase 3 specs and between those specs and
the already-built code they must interface with.

**Stage B (after Phase 3):** Full review — both spec conformance and code
quality — across the complete system. Findings will be actionable because
nothing is about to change.

## Stage A: Pre-Phase-3 Spec Consistency Check

Run haiku agents in parallel on the Phase 3 specs. Each agent reads one spec
plus the relevant already-built interfaces it depends on. Questions to answer:

- Do the Phase 3 specs agree with each other where they overlap?
- Do they agree with the APIs/traits already implemented in sync-protocol
  and communications?
- Are there requirements that contradict decisions already baked into the
  built code?
- Are there ambiguities that would force the implementing session to guess?

This is pattern-matching work — haiku is good at it, and running agents in
parallel keeps wall-clock time short.

### Phase 3 Specs to Check

- alias-file-format.md (must implement SyncStorage trait from sync-protocol)
- email-processing.md (email_format and email_auth modules)
- postfix-integration.md (postfix module, interacts with installation)
- daemon-lifecycle.md (application module, wires everything together)
- cert-management.md (cert_watch, feeds into communications crate)

### Already-Built Interfaces to Check Against

- sync-protocol: SyncStorage trait, SyncEngine, TransactionStore
- communications: PeerTransport, PeerListener, TlsState reload API
- binary crate: constants, CLI args, runtime_config, installation entry points

## Stage B: Post-Phase-3 Full Review

### Pass 1: Spec Conformance (per-spec, haiku agents, parallel)

For each spec that has corresponding code, a haiku agent reads the spec and
the relevant source files. It reports three categories:

1. **Deviations** — where the code does something different from what the spec
   says. These are the most interesting: they likely mark spec problems that
   were silently resolved during implementation.

2. **Additions** — where the code does something the spec doesn't mention.
   This is gap-filling by the implementing session. May be correct, may be
   wrong, but the spec author never approved it.

3. **Omissions** — where the spec requires something the code doesn't do.
   Could be unfinished work, could be silent disagreement with a requirement.

Each agent gets one spec + the corresponding source files. Tight context,
narrow question.

### Pass 2: Code Quality (per-crate, opus, sequential)

After spec conformance is understood, review each crate for intrinsic quality:
error handling, API design, edge cases, test adequacy, security. Done with
the stronger model because these are judgment calls. Prioritized by risk:

1. **communications** — TLS, certificate pinning, mutual auth. Security-critical.
2. **sync-protocol** — correctness-critical foundation.
3. **binary crate** — installation, runtime_config, mock_commands.
4. **alias-file** — data integrity, parsing correctness.

Each crate is reviewed in its own session to keep context focused.

## Cost Control

- Haiku agents for mechanical pattern-matching (spec vs. code, spec vs. spec).
  ~1/10 the cost of opus, run in parallel for wall-clock savings.
- Opus for judgment calls (quality, security, design), only on focused context.
- One crate or one spec at a time. Never load the whole project into one context.
- Review haiku findings before spending opus time — filter noise first.

## What Success Looks Like

**Stage A:** Confidence that the Phase 3 specs are internally consistent and
compatible with the built foundation. Any contradictions or ambiguities are
resolved before implementation begins.

**Stage B:** A list of concrete findings, categorized and prioritized:

- Spec problems discovered via implementation deviations
- Gaps where code needs to be added or corrected
- Quality issues worth fixing before release
- Confirmation that the full system is solid
