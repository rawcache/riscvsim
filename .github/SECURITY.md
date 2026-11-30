# Security policy

## Reporting a vulnerability

Please report security problems privately, not in a public issue. Use
GitHub's private vulnerability reporting: open the **Security** tab of this
repository and choose **Report a vulnerability**. Only the maintainers can
see the report.

Helpful details: the `riscvsim --version` output, your operating system,
the exact command or input, what happened, and what an attacker could gain.

## Scope

- **The `riscvsim` command-line tool**, including the assemblers and
  translators in `sim-engine`: for example a crash, hang or unbounded
  memory use on some input, which the limits in `sim-engine/src/limits.rs`
  are meant to prevent.
- **The local server started by `riscvsim serve`.** It binds to the
  loopback address (`127.0.0.1`) only and keeps one session in memory.
  Anything that lets another machine, or another web page in your browser,
  read or change that session is in scope.
- **The installer script** (`.github/release/install.sh`, attached to each
  release) and the release archives and checksums.

Problems with the studyriscv.com website can be reported the same way.

## What to expect

This is a small project maintained in spare time, so there is no fixed
response time. Reports are read, acknowledged when they are understood,
and fixed in a new release when they are confirmed. Please allow a
reasonable time for a fix before disclosing publicly. With your permission,
you will be credited in the release notes.

Fixes go into the latest release only; older versions are not patched.
