# `dns://system` asks the followed adapter's resolver directly

Spec `rules/probe.md` has `dns://system` resolve a random name under `system_dns_domain` "through the OS resolver". On Windows that resolver is the DNS Client service, which retries across servers and adapters and gives no timing of its own beyond the call's.

The Prober instead sends its own query to the first IPv4 DNS server of the adapter carrying the default route (`probe::win::system_resolver`, from `GetAdaptersAddresses`), over the same socket path as other `dns://` Probes. It asks a fresh `<12 random a–z0–9>.<system_dns_domain>` each Round (`model::random_system_name`), so no cache answers it and the server has to go upstream, which is what the spec measures. The RTT is the server's answer, not the DNS Client's retries, and a pinned `via` sends it on that Link ([research 07](../research/07-pauses-and-links.md)).

This is a departure for this app's normal use (spec ADR 0002): it replaces "through the OS resolver". No vector is voided.

## Consequences

- A second or IPv6-only DNS server is not measured.
- With `via` pinned to another adapter, the server is still the default-route adapter's.
