# Minternet dedicated VPS relay — synthetic interoperability qualification

This package is **not** a production browser extension or a tested live Arlo integration. It adapts the previously qualified Minternet private connector to a separately isolated TLS service on the existing VPS. It may expose only synthetic labels and test phrases; it does not read a real browser, cookies, passwords or other applications. Access expires absolutely within an hour. The production browser feature remains disabled.

## Isolated deployment prerequisites

- Target only the owner's existing Contabo VPS `vmi3880390` (`185.176.231.16`).
- A new, dedicated `minternet-relay.somniel.com` DNS record, with a publicly trusted certificate issued solely for this hostname; TCP port 8443 must be approved and available. Do **not** modify the existing Shellagram container, gateway, database, certificate, firewall policies, or credentials. The installer refuses to proceed without the exact DNS result, independent valid key/certificate, free port, and exact server hostname. It will not request certificates or change DNS/firewall settings itself.
- Use a verified official `node@sha256:<digest>` OCI image. No new subscription is required. No private key or API credential is included in the package.
- Provision two independent 256-bit bearer tokens through the approved secure workflow; configure only their SHA-256 hexadecimal digests on the service. The connector credential cannot arm the device. Never put credentials in source, shell history, chat, or logs.

Run `tools/agent-relay/contabo/install-local.sh` for dry preflight. Only after all prerequisites and the public synthetic test are approved, set the documented `MINTERNET_PILOT_*` environment variables and run `tools/agent-relay/contabo/install-local.sh --start`. The installer starts one read-only non-root, resource-limited Docker container on a newly named network, mounts only the five relay source files and a dedicated copy of the independently provided TLS files, and never reaches an existing app volume or Docker socket. It performs an HTTPS health check with standard TLS certificate validation. The pilot stops at the specified absolute deadline, no persistent data, no restart policy. No external route is opened if prerequisites fail.

## Qualification

The actual dedicated TLS implementation passed its native Node HTTPS test (trusted test CA, untrusted CA rejection, wrong host denial, cross-role credential rejection, fixture-only data projection, and revocation). Fourteen targeted relay tests passed. Local whole-repo suite: 646/647, with one pre-existing Unix socket test blocked by the execution sandbox's EPERM; the earlier Linux CI run passed that test. The Docker installer passed Bash syntax and dry-preflight checks, but the live Contabo Docker container/certificate, public DNS, Arlo call, and real Minternet end-to-end operation remain unverified. Do not represent it as deployed.
