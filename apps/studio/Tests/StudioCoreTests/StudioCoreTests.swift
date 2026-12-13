import XCTest
@testable import StudioCore

final class StudioCoreTests: XCTestCase {
    func testMachinesTable() {
        let out = """
        NAME                     ARCH       MEMORY  PAIRED   ADDRESS
        Michaels-iMac            x86_64     128 GB  yes      169.254.132.52:7420
        Spare-mini               aarch64     16 GB  no       192.168.1.20:7420
        """
        let m = MC.parseMachinesTable(out)
        XCTAssertEqual(m.count, 2)
        XCTAssertEqual(m[0].name, "Michaels-iMac")
        XCTAssertEqual(m[0].arch, "x86_64")
        XCTAssertEqual(m[0].memoryBytes, 128 << 30)
        XCTAssertTrue(m[0].paired)
        XCTAssertEqual(m[0].address, "169.254.132.52:7420")
        XCTAssertFalse(m[1].paired)
        XCTAssertTrue(MC.parseMachinesTable("No MacCluster agents found. Is `mc-agent` running?").isEmpty)
    }

    func testMachinesJSON() {
        let json = """
        [{"name":"Michaels-iMac","fingerprint":"ab","arch":"x86_64","memory_bytes":137438953472,
          "addrs":["169.254.132.52:7420"],"paired":true}]
        """
        let m = MC.parseMachinesJSON(json)
        XCTAssertEqual(m?.first?.name, "Michaels-iMac")
        XCTAssertEqual(m?.first?.address, "169.254.132.52:7420")
        XCTAssertEqual(m?.first?.paired, true)
        XCTAssertNil(MC.parseMachinesJSON("not json"))
    }

    func testSnapshotDecodes() throws {
        // Shape of GET /api from cli/mc/src/ui.rs.
        let json = """
        {"local_name":"Michaels-MacBook-Pro",
         "local":{"total":17179869184,"app":6000000000,"wired":2000000000,"compressed":3000000000,
                  "cached":1000000000,"free":100000000,"swap_used":12000000000,"swap_total":13000000000,
                  "pressure_free_pct":34,"swapped_in":5,"swapped_out":7},
         "units":[{"pid":22916,"name":"next dev – web","detail":"node .../next dev","kind":"movable",
                   "memory":6400000000,"processes":4,"hint":"Dev server"},
                  {"pid":1,"name":"Xcode","detail":"/Applications/Xcode.app/Contents/MacOS/Xcode","kind":"local",
                   "memory":1,"processes":1,"hint":""}],
         "wear":{"swap_written":1,"uptime_secs":2,"ssd":null,"smartctl_missing":true},
         "paused":[{"pid":5,"name":"Zude","pids":[5],"memory":9,"at":1}],
         "last_move":null,"move_tail":[],
         "move_progress":{"stage":"sending","percent":50,"detail":"sent 1 GB"},
         "worker":{"name":"Michaels-iMac","address":"169.254.132.52:7420","link":"Thunderbolt Bridge",
                   "memory":{"total":137438953472,"app":1,"wired":1,"compressed":0,"cached":1,"free":1,
                             "swap_used":0,"swap_total":0,"pressure_free_pct":null,"swapped_in":0,"swapped_out":0},
                   "jobs":[{"job_id":"8c1b7f53-1b8b-4f0a-9a43-1d3c1e1f0a11","client":"Michaels-MacBook-Pro",
                            "program":"pnpm","workspace":"Business_In_A_Box","memory":671000000,"processes":12,"running_secs":90}],
                   "offloaded":671000000,"pool_in":671000000,
                   "info":{"name":"Michaels-iMac","arch":"x86_64","cpu_cores":6,"memory_bytes":137438953472,
                           "macos":"15.6","xcode":"26.3 (17C529)"}},
         "error":null}
        """
        let s = try Snapshot.decode(Data(json.utf8))
        XCTAssertEqual(s.localName, "Michaels-MacBook-Pro")
        XCTAssertEqual(s.local.pressureFreePct, 34)
        XCTAssertEqual(s.local.used, 11_000_000_000)
        XCTAssertEqual(s.units.first?.kind, .movable)
        XCTAssertTrue(s.units[1].isGUIApp)
        XCTAssertEqual(s.moveProgress?.percent, 50)
        XCTAssertEqual(s.moveProgress?.title, "Copying changed files")
        XCTAssertEqual(s.worker?.poolIn, 671_000_000)
        XCTAssertEqual(s.worker?.jobs.first?.workspace, "Business_In_A_Box")
        XCTAssertEqual(s.worker?.info?.isIntel, true)
        XCTAssertEqual(s.worker?.info?.labels.last, "Xcode 26.3 (17C529)")
        XCTAssertEqual(s.paused.first?.name, "Zude")
    }

    func testOlderSnapshotStillDecodes() throws {
        // An older mc without units, wear or worker info.
        let s = try Snapshot.decode(Data(#"{"local_name":"x","local":{"total":1},"error":"worker did not answer"}"#.utf8))
        XCTAssertEqual(s.error, "worker did not answer")
        XCTAssertTrue(s.units.isEmpty)
        XCTAssertNil(s.worker)
    }

    func testDuplicates() throws {
        let json = """
        {"units":[
          {"pid":1,"name":"convex-dev/mcp-server (MCP server) (from Cursor)","detail":"","kind":"local","memory":1,"processes":1,"hint":""},
          {"pid":2,"name":"convex-dev/mcp-server (MCP server) (from Claude)","detail":"","kind":"local","memory":1,"processes":1,"hint":""},
          {"pid":3,"name":"Xcode","detail":"","kind":"local","memory":1,"processes":1,"hint":""},
          {"pid":4,"name":"a","detail":"","kind":"local","memory":1,"processes":1,"hint":"","group":"g"},
          {"pid":5,"name":"b","detail":"","kind":"local","memory":1,"processes":1,"hint":"","group":"g","is_app":true}]}
        """
        let s = try Snapshot.decode(Data(json.utf8))
        let d = s.units.duplicateGroups
        XCTAssertEqual(d.count, 2)
        XCTAssertEqual(d["convex-dev/mcp-server (mcp server)"]?.count, 2)
        XCTAssertEqual(d["g"]?.count, 2)
        XCTAssertTrue(s.units[4].isGUIApp)
    }

    func testDemoSnapshot() throws {
        let s = try Snapshot.decode(Data(Snapshot.demoJSON.utf8))
        XCTAssertNotNil(s.worker)
        XCTAssertFalse(s.units.duplicateGroups.isEmpty)
        let w = try Snapshot.decode(Data(Snapshot.demoWorkerJSON.utf8))
        XCTAssertEqual(w.hosting?.jobs.count, 2)
        XCTAssertEqual(w.hosting?.poolIn, 7_100_000_000)
    }

    func testInterruptedMoves() throws {
        let s = try Snapshot.decode(Data(#"{"interrupted_moves":[{"mover":4242,"tool":"pnpm","args":["dev"],"cwd":"/x/web","ports":[3000],"at":1}]}"#.utf8))
        XCTAssertEqual(s.interruptedMoves.first?.command, "pnpm dev")
        XCTAssertEqual(s.interruptedMoves.first?.ports, [3000])
    }

    func testCleanScanDecodes() throws {
        let s = try Cleanup.parseScan(Cleanup.demoScanJSON)
        XCTAssertEqual(s.items.count, 5)
        XCTAssertTrue(s.items[1].busy)
        XCTAssertEqual(s.items[1].inUseBy, "next dev (pid 2002)")
        XCTAssertEqual(s.skipped?.first?.reason, "pnpm store")
    }

    func testPauseRequest() throws {
        let s = try Snapshot.decode(Data(#"{"pause_request":{"id":"a1","pid":9,"name":"Zude","key":"Zude","is_app":true,"memory":9000000000,"growth_per_min":1500000000,"reason":"near the swap limit","at":1,"expires":46,"answer":null},"pause_policy":{"Zude":"never"}}"#.utf8))
        XCTAssertEqual(s.pauseRequest?.growthPerMin, 1_500_000_000)
        XCTAssertEqual(s.pauseRequest?.isApp, true)
        XCTAssertEqual(s.pausePolicy["Zude"], "never")
    }

    func testUnknownKind() throws {
        let s = try Snapshot.decode(Data(#"{"units":[{"pid":1,"name":"a","detail":"","kind":"new_kind","memory":1,"processes":1,"hint":""}]}"#.utf8))
        XCTAssertEqual(s.units.first?.kind, .unknown)
    }

    func testPairingCodeFromLog() {
        let log = [
            "mc-agent: Michaels-iMac (X86_64, 6 cores, 128 GB) listening on port 7420",
            "pairing code: 363030  (enter this in `mc pair` on the other Mac)",
            "paired with Michaels-MacBook-Pro",
            "pairing code: 048215  (enter this in `mc pair` on the other Mac)",
        ]
        XCTAssertEqual(WorkerAgent.pairingCode(in: log), "048215")
        XCTAssertNil(WorkerAgent.pairingCode(in: ["nothing"]))
    }

    func testFormat() {
        XCTAssertEqual(Format.bytes(512 << 20), "512 MB")
        XCTAssertEqual(Format.bytes(3 << 29), "1.5 GB")
        XCTAssertEqual(Format.bytes(128 << 30), "128 GB")
        XCTAssertEqual(Format.bytes(56 << 40), "56.0 TB")
        XCTAssertEqual(Format.duration(3725), "1h 2m")
    }
}
