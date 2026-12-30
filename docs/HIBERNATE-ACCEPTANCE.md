# Optional Hibernate (upstream N20)

The old profile, taskbar power menu and all existing Sleep/Restart/Lock,
Sign out and Shut down commands remain unchanged by default. Settings →
General → Windows → Show Hibernate opts in to one additional command in
the power menu and Start search. No new shortcut or background trigger.
This does not turn Windows hibernation on, create a hiberfile, change
power policy, request administrator rights or install a helper.

Windows must positively admit hibernation: `IsPwrHibernateAllowed`,
successful `GetPwrCapabilities`, S4, present hiberfil.sys and the exact
SDK full hiberfile type (reduced is for fast startup only). The documented
Shell NoClose restriction and device ShowHibernateOption ADMX policy are
honored; absent ADMX policy requires positive enabled native menu setting.
An unreadable/malformed policy is denied, and a present effective
PolicyManager device Start HideHibernate value can only deny. We do not
claim a complete enterprise MDM policy discovery service. A missing or
unknown native availability never adds the row.

No background capability polling while disabled; re-read only when opening
the relevant view or editing search, processing existing Windows settings/power
notifications, and immediately before action. The menu and result use separate
typed ephemeral revisions. Exact current monitor, rendered hit map, source menu/
search invocation, and opt-in are required; the direct keyboard Enter route
also requires exact selected visible search primary row and current own focused
editor. Stale/retired, hidden, different monitor, or re-enabled prior entries
cannot invoke the command. The source must be the current non-Gone
overlay/front; both exact SmoothShell HWNDs of the present process and UI
thread must be visible, non-iconic and positively uncloaked. The whole row
must fit the actual glass, scrolled viewport and monitor, with the current
center and interior corners matching the same hit target. A sliver, hidden
or obscured source is rejected. The current thread's WinSta0\Default desktop
must positively report that it receives input (UOI_IO), and its own WTS
session must be Active with a current foreground in the same session.
These are read-only checks, without opening/changing a desktop or requiring
foreground from a passive pointer menu.

No queued execution or fallback to another power action. On dispatch,
recheck native availability and interactive source, consume both revisions,
and recheck the same active interactive session even after closing the
view/before enabling the assigned privilege and immediately before the
single power call. On lost/unknown proof, stop.

The ordinary already-assigned shutdown privilege used by existing Sleep is the
only token privilege requested, temporarily enabled with its exact previous
state and restored after the synchronous operation/failure, including cleanup
on error. If not assigned or activation is denied, do nothing. No runas,
UAC, forced wake disabling, command line, or new rights. The native action
is `SetSuspendState(true,false,false)`; normal Windows controls and wake
events remain in force. No real power operation is performed in synthetic
development/native tests; an actual Win10/Win11 x64 S4/resume remains a manual
acceptance task on a disposable device. Test disabled OS and reduced hiberfile,
unknown/malformed setting, administrator hide, stale receipt, native power menu/
Start, screen changes and wake. OS confirmation of hibernation is not claimed.

Primary API and policy references:
- [IsPwrHibernateAllowed](https://learn.microsoft.com/en-us/windows/win32/api/powrprof/nf-powrprof-ispwrhibernateallowed)
- [GetPwrCapabilities](https://learn.microsoft.com/en-us/windows/win32/api/powerbase/nf-powerbase-getpwrcapabilities)
- [SYSTEM_POWER_CAPABILITIES](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-system_power_capabilities)
- [System power states / full and reduced hiberfiles](https://learn.microsoft.com/en-us/windows/win32/power/system-power-states)
- [SetSuspendState](https://learn.microsoft.com/en-us/windows/win32/api/powrprof/nf-powrprof-setsuspendstate)
- [AdjustTokenPrivileges](https://learn.microsoft.com/en-us/windows/win32/api/securitybaseapi/nf-securitybaseapi-adjusttokenprivileges)
- [Explorer ShowHibernateOption](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-admx-windowsexplorer#showhibernateoption)
- [Start HideHibernate](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-start#hidehibernate)
- [GetUserObjectInformationW / UOI_IO](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getuserobjectinformationw)
- [Interactive window station](https://learn.microsoft.com/en-us/windows/win32/winstation/window-stations)
- [WTSQuerySessionInformationW](https://learn.microsoft.com/en-us/windows/win32/api/wtsapi32/nf-wtsapi32-wtsquerysessioninformationw)
