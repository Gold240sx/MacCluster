import Foundation

extension Snapshot {
    /// Realistic sample data (MacBook + iMac) for screenshots and UI work.
    /// Used when the app runs with MC_STUDIO_DEMO=1.
    /// The iMac's side: its own memory and the work it carries.
    public static let demoWorkerJSON = """
    {"local_name":"Michaels-iMac",
     "local":{"total":137438953472,"app":14200000000,"wired":4100000000,"compressed":0,"cached":21000000000,
              "free":98000000000,"swap_used":0,"swap_total":0,"pressure_free_pct":88,"swapped_in":0,"swapped_out":0},
     "units":[],
     "wear":{"swap_written":0,"uptime_secs":1209600,
             "ssd":{"data_written":38000000000000,"data_read":52000000000000,"percent_used":4,"power_on_hours":21500},
             "smartctl_missing":false},
     "paused":[],"move_tail":[],
     "hosting":{"pool_in":7100000000,"clients":["Michaels-MacBook-Pro"],
       "jobs":[{"job_id":"8c1b7f53-1b8b-4f0a-9a43-1d3c1e1f0a11","client":"Michaels-MacBook-Pro","program":"pnpm dev",
                "workspace":"Business_In_A_Box","memory":5200000000,"processes":14,"running_secs":5400},
               {"job_id":"9d2c8e64-2c9c-5a1b-8b54-2e4d2f2a1b22","client":"Michaels-MacBook-Pro","program":"swift test",
                "workspace":"Y00tubeKit","memory":1900000000,"processes":3,"running_secs":155}]},
     "error":"no paired Macs yet"}
    """

    public static let demoJSON = """
    {"local_name":"Michaels-MacBook-Pro",
     "local":{"total":17179869184,"app":7300000000,"wired":2100000000,"compressed":3400000000,"cached":1900000000,
              "free":420000000,"swap_used":11800000000,"swap_total":13958643712,"pressure_free_pct":31,
              "swapped_in":1000,"swapped_out":2000},
     "units":[
      {"pid":2001,"name":"Zude","detail":"/Users/me/Library/Developer/Xcode/DerivedData/Zude/Build/Products/Debug/Zude.app/Contents/MacOS/Zude","kind":"local","memory":9800000000,"processes":1,"hint":"App: has to stay on this Mac.","is_app":true},
      {"pid":2002,"name":"next dev – web (Business_In_A_Box)","detail":"node /Users/me/dev/Business_In_A_Box/node_modules/.bin/next dev --turbo","kind":"movable","memory":6400000000,"processes":5,"hint":"Dev server: can run on Michaels-iMac"},
      {"pid":2003,"name":"Cursor","detail":"/Applications/Cursor.app/Contents/MacOS/Cursor","kind":"local","memory":3900000000,"processes":28,"hint":"App: has to stay on this Mac.","is_app":true},
      {"pid":2004,"name":"lldb-rpc-server","detail":"/Applications/Xcode.app/Contents/SharedFrameworks/LLDB.framework/Resources/lldb-rpc-server","kind":"restartable","memory":3500000000,"processes":1,"hint":"Stop the debug session in Xcode to free it."},
      {"pid":2005,"name":"Gradle daemon","detail":"java -Xmx2048m org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.9","kind":"stoppable","memory":1700000000,"processes":1,"hint":"Idle for 14 min. The next build starts a new one."},
      {"pid":2006,"name":"Kotlin compile daemon","detail":"java KotlinCompileDaemon","kind":"stoppable","memory":1100000000,"processes":1,"hint":"Idle for 14 min."},
      {"pid":2007,"name":"vitest – api","detail":"node /Users/me/dev/Business_In_A_Box/node_modules/.bin/vitest","kind":"movable","memory":980000000,"processes":3,"hint":"Test run: can run on Michaels-iMac"},
      {"pid":2011,"name":"convex-dev/mcp-server (MCP server) (from Cursor)","detail":"node /Users/me/.npm/_npx/convex/mcp-server","kind":"local","memory":240000000,"processes":1,"hint":"Has to stay on this Mac."},
      {"pid":2012,"name":"convex-dev/mcp-server (MCP server) (from Cursor)","detail":"node /Users/me/.npm/_npx/convex/mcp-server","kind":"local","memory":236000000,"processes":1,"hint":"Has to stay on this Mac."},
      {"pid":2013,"name":"convex-dev/mcp-server (MCP server) (from Claude)","detail":"node /Users/me/.npm/_npx/convex/mcp-server","kind":"local","memory":233000000,"processes":1,"hint":"Has to stay on this Mac."},
      {"pid":2014,"name":"convex-dev/mcp-server (MCP server) (from Claude)","detail":"node /Users/me/.npm/_npx/convex/mcp-server","kind":"local","memory":231000000,"processes":1,"hint":"Has to stay on this Mac."},
      {"pid":2015,"name":"TypeScript language server (from Cursor)","detail":"node tsserver.js","kind":"local","memory":610000000,"processes":1,"hint":"Has to stay on this Mac."},
      {"pid":2016,"name":"TypeScript language server (from Cursor)","detail":"node tsserver.js","kind":"local","memory":580000000,"processes":1,"hint":"Has to stay on this Mac."}],
     "wear":{"swap_written":184000000000,"uptime_secs":302400,
             "ssd":{"data_written":61000000000000,"data_read":98000000000000,"percent_used":9,"power_on_hours":4120},
             "smartctl_missing":false},
     "pause_request":{"id":"demo","pid":2001,"name":"Zude","key":"Zude","is_app":true,"memory":9800000000,
       "growth_per_min":1500000000,"reason":"swap is at 92% of its limit","at":1765620000,"expires":4102444800,"answer":null},
     "pause_policy":{"Cursor":"never","node (vitest)":"always"},
     "paused":[],
     "last_move":null,"move_tail":[],
     "move_progress":null,
     "worker":{"name":"Michaels-iMac","address":"169.254.132.52:7420","link":"Thunderbolt Bridge",
               "memory":{"total":137438953472,"app":14200000000,"wired":4100000000,"compressed":0,"cached":21000000000,
                         "free":98000000000,"swap_used":0,"swap_total":0,"pressure_free_pct":88,"swapped_in":0,"swapped_out":0},
               "jobs":[{"job_id":"8c1b7f53-1b8b-4f0a-9a43-1d3c1e1f0a11","client":"Michaels-MacBook-Pro","program":"pnpm dev",
                        "workspace":"Business_In_A_Box","memory":5200000000,"processes":14,"running_secs":5400},
                       {"job_id":"9d2c8e64-2c9c-5a1b-8b54-2e4d2f2a1b22","client":"Michaels-MacBook-Pro","program":"swift test",
                        "workspace":"Y00tubeKit","memory":1900000000,"processes":3,"running_secs":155}],
               "offloaded":7100000000,"pool_in":7100000000,
               "info":{"name":"Michaels-iMac","arch":"x86_64","cpu_cores":6,"memory_bytes":137438953472,
                       "macos":"15.6","xcode":"26.3 (17C529)"}},
     "error":null}
    """
}
