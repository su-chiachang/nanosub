import CoreGraphics
import Foundation
let process = Process()
process.executableURL = URL(fileURLWithPath: CommandLine.arguments[1])
process.arguments = Array(CommandLine.arguments.dropFirst(2))
process.standardOutput = FileHandle.nullDevice
process.standardError = FileHandle.nullDevice
let start = Date()
try! process.run()
let pid = process.processIdentifier
func descendants(_ root: Int32) -> [Int32] {
    let task = Process(); task.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
    task.arguments = ["-P", String(root)]
    let pipe = Pipe(); task.standardOutput = pipe
    try? task.run(); task.waitUntilExit()
    let text = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
    let kids = text.split(separator: "\n").compactMap { Int32($0) }
    return kids + kids.flatMap(descendants)
}
func rssMB(_ pids: [Int32]) -> Double {
    let task = Process(); task.executableURL = URL(fileURLWithPath: "/bin/ps")
    task.arguments = ["-o", "rss=", "-p", pids.map(String.init).joined(separator: ",")]
    let pipe = Pipe(); task.standardOutput = pipe
    try? task.run(); task.waitUntilExit()
    let text = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
    return text.split(separator: "\n").compactMap { Double($0.trimmingCharacters(in: .whitespaces)) }.reduce(0, +) / 1024
}
var found = false
while Date().timeIntervalSince(start) < 20 {
    let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
    if list.contains(where: { ($0["kCGWindowOwnerPID"] as? Int32) == pid && ($0["kCGWindowIsOnscreen"] as? Bool) == true }) { found = true; break }
    usleep(5000)
}
let elapsed = Date().timeIntervalSince(start)
sleep(4)
let kids = descendants(pid)
print(found ? String(format: "window %.0f ms", elapsed * 1000) : "no window", String(format: "| RSS main %.0f MB, with %d child procs %.0f MB", rssMB([pid]), kids.count, rssMB([pid] + kids)))
process.terminate()
