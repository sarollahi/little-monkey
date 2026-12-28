// Stands in for monkey-cli: says how it was started, returns every message, and
// tries to leave the sandbox.
import Foundation

func say(_ value: [String: Any]) {
    let text = try! JSONSerialization.data(withJSONObject: value)
    var bytes = withUnsafeBytes(of: UInt32(text.count)) { Data($0) }
    bytes.append(text)
    FileHandle.standardOutput.write(bytes)
}

func canWrite(_ path: String) -> Bool {
    (try? Data("x".utf8).write(to: URL(fileURLWithPath: path))) != nil
}

let home = ProcessInfo.processInfo.environment["HOME"] ?? ""
let data = home + "/Library/Application Support/com.littlemonkey.app"
say([
    "arguments": Array(CommandLine.arguments.dropFirst()),
    "inside": canWrite(data + "/chrome/safari-test"),
    "outside": canWrite(data + "/safari-test") || canWrite(home + "/safari-test"),
])
while let head = try? FileHandle.standardInput.read(upToCount: 4), head.count == 4 {
    let length = Int(head.withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) })
    var text = Data()
    while text.count < length, let more = try? FileHandle.standardInput.read(upToCount: length - text.count) { text.append(more) }
    let message = try! JSONSerialization.jsonObject(with: text) as! [String: Any]
    if message["end"] != nil { break }
    say(["got": message])
}
