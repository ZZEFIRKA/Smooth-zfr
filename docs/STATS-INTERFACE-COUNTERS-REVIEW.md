# Network rate counter safety

This reimplements the prior network-rate correction after the cloud workspace reset.
It is a new review source revision, not the old 09bb380 commit.

The display uses one selected local default-route interface rather than summing stacked
VPN/Wi-Fi counters. A valid sample must return a nonzero LUID and interface GUID, an
active interface, and a matching route/index/LUID before and after the row lookup.
Only comparable identity and monotonic 100ms–5s intervals produce rates. Missing
readings, different interface identity, either counter rolling back or invalid elapsed
time invalidate both rates and establish a new baseline when possible. Two unchanged
valid counters are a measured 0; missing evidence is unknown. Bar shows an em dash and
the network panel reports Awaiting refresh. History is cleared, not padded with false
zero history, while measurements are unavailable.

The route lookup uses existing Windows IP Helper APIs, not a request to the internet.
These APIs cannot make route/counter sampling wholly atomic across an unobserved
route ABA or driver counter discontinuity; this rejects observable inconsistent
identity/state without claiming universal network throughput, Internet connectivity or
all interfaces. The display remains bytes/sec of the selected route interface.

API references:
- [GetBestInterface](https://learn.microsoft.com/windows/win32/api/iphlpapi/nf-iphlpapi-getbestinterface)
- [ConvertInterfaceIndexToLuid](https://learn.microsoft.com/windows/win32/api/netioapi/nf-netioapi-convertinterfaceindextoluid)
- [GetIfEntry2](https://learn.microsoft.com/windows/win32/api/netioapi/nf-netioapi-getifentry2)
- [MIB_IF_ROW2](https://learn.microsoft.com/windows/win32/api/netioapi/ns-netioapi-mib_if_row2)

Five standalone portable fixtures exercise known idle, route change/LUID reuse,
failed/invalid identity, counter rollback in either direction, and invalid timing.
Native cross-check is a gate in the next combined Windows source review; no actual
network APIs or network setting changes were performed during cloud reconstruction.
