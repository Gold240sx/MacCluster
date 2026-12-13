# Can the MacBook overflow its memory into the iMac?

Question (Michael, 2026-12-13): a Thunderbolt link to the iMac's RAM is
slower than local memory, but the alternative isn't "local swap". It's the
MacBook running out of memory and losing work. Can MacCluster give the
MacBook real memory overflow into the iMac?

## How a Mac actually runs out of memory

- macOS compresses memory first, then swaps compressed pages to files on
  the boot disk's VM volume (`/System/Volumes/VM`).
- The amount of swap is **capped by the kernel, based on installed RAM**,
  not by free disk space. When usage approaches that cap, macOS shows
  "Your system has run out of application memory", then starts killing
  processes. Apple DTS describes this in
  [Apple Developer Forums thread 809830](https://developer.apple.com/forums/thread/809830).
  On a 16 GB Mac this is the "crash" to prevent.
- The cap can only be raised with the undocumented `vm_compression_limit`
  boot argument, which needs reduced security on Apple Silicon. That's not
  something a product can ask users to do.

## Options for page-level overflow to the iMac

| Option | Feasible? | Why |
|---|---|---|
| Point swap at an iMac-backed volume (SMB/NFS, network disk image, iSCSI) | ❌ | Swap location is fixed to the boot container's VM volume. The old `dynamic_pager` settings live on the sealed system volume and no longer apply. It wouldn't raise the RAM-based cap anyway. |
| Kernel extension acting as a remote-memory pager | ❌ | Kexts are deprecated and need reduced security on Apple Silicon. There's no supported pager interface. |
| DriverKit / FSKit remote block device | ❌ for swap | These can expose a remote disk, but swap can't be placed on it (see above). |
| User-space paging (like Linux `userfaultfd`) | ❌ | macOS has no equivalent. |
| Opt-in library: apps allocate big buffers as files memory-mapped from an iMac share | ⚠️ possible, narrow | File-backed mappings aren't counted against the swap cap, but only code written to use it benefits, and every page fault crosses the network. Worth keeping as a later SDK idea, not a fix for Cursor or Xcode. |
| **Move whole processes** (what MacCluster does) | ✅ | Their memory lives entirely in the iMac's RAM, at full speed there. Only their I/O crosses Thunderbolt. |

**Conclusion:** true memory overflow isn't possible on macOS without
weakening system security. The reliable way to stop the crash is to (1)
keep heavy work off the MacBook and (2) catch runaway growth before the
swap cap, then act without losing work.

## Crash-prevention plan (`mc guard`, next)

1. **Know the headroom.** Track swap used, compressor size and macOS's
   memory-free level, and estimate time to the swap cap from the growth rate.
2. **Find the runaway.** Sample process footprints and name the fastest
   grower (e.g. a leaking debug build), not just the biggest.
3. **Escalate:**
   - *Warning:* notify, and move dev servers and test runs to the iMac.
   - *Critical* (cap close, or minutes away at the current rate): **pause**
     the runaway process with SIGSTOP. Its memory stays intact and it can
     be resumed with a click, so nothing is lost and the rest of the Mac
     keeps working. GUI apps are only paused if the user allowed it.
4. **Check the VM volume's free disk space** as well.
