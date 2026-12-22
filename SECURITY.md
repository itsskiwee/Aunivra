# Security reporting

Report vulnerabilities privately through the repository's private vulnerability
reporting feature when available. If it is unavailable, contact a maintainer
through a private channel listed on their repository profile. Avoid posting
exploit details or sensitive logs in public issues.

Include the affected commit or release, architecture, reproduction steps,
observed impact and relevant sanitized logs. Use disposable virtual machines
when reproducing issues. Maintainers should acknowledge reports, reproduce them,
coordinate a fix and agree on disclosure timing with the reporter.

The current development build has not undergone independent security review.
See the [security architecture](implementation/security-architecture.md) for
the supported threat model and known limitations.
