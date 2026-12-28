import Foundation

/// The connections of the extension to the app. Each one runs the app's command
/// line program, as other browsers do themselves (`chrome_bridge.rs`), and passes
/// on what it says without looking into it.
///
/// This runs in the sandbox that Safari asks for, and so does the program: they
/// reach the folder that `Extension.entitlements` names, and nothing else of the
/// user's.
final class Connections {
    typealias Answer = [String: Any]

    static let shared = Connections()

    /// How long a message waits here for something to say. Safari has to see an
    /// answer now and then to keep the extension running.
    private static let longestWait = 20.0
    /// An extension that Safari ended does not come back for its connection.
    private static let longestSilence = 60.0

    private var open: [String: Connection] = [:]
    /// Everything about `open` happens here.
    private let queue = DispatchQueue(label: "connections")

    private init() {
        // A program that has ended is an error to handle, not the end of this one.
        signal(SIGPIPE, SIG_IGN)
    }

    func answer(_ message: [String: Any], reply: @escaping (Answer) -> Void) {
        queue.async { self.carryOut(message, reply) }
    }

    private func carryOut(_ message: [String: Any], _ reply: @escaping (Answer) -> Void) {
        guard let name = message["connection"] as? String else { return reply(["closed": true]) }
        switch message["step"] as? String {
        case "open":
            do {
                open[name] = try Connection(queue: queue) { self.open[name] = nil }
                reply([:])
            } catch {
                reply(["closed": true, "problem": error.localizedDescription])
            }
        case "send":
            guard let text = message["message"] as? String, let connection = open[name], connection.send(text) else {
                return reply(["closed": true])
            }
            reply([:])
        case "wait":
            guard let connection = open[name] else { return reply(["closed": true]) }
            connection.wait(Self.longestWait, Self.longestSilence, reply)
        default:
            reply([:])
        }
    }
}

/// One run of the app's program.
private final class Connection {
    /// Together with a larger one, messages wait for the next answer.
    private static let mostAtOnce = 1024 * 1024
    /// What the program takes for the sign that Safari started it.
    private static let origin = "safari-web-extension://com.littlemonkey.app.safari"

    private let queue: DispatchQueue
    private let ended: () -> Void
    private let program = Process()
    private let input = Pipe()
    private let output = Pipe()
    private var arrived: [String] = []
    private var waiting: ((Connections.Answer) -> Void)?
    /// Tells one wait from the next.
    private var waits = 0

    init(queue: DispatchQueue, ended: @escaping () -> Void) throws {
        self.queue = queue
        self.ended = ended
        // …/Little Monkey.app/Contents/PlugIns/<this>.appex
        let contents = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent()
        program.executableURL = contents.appendingPathComponent("MacOS/monkey-cli")
        program.arguments = [Self.origin]
        // In the sandbox, HOME is a folder of this extension's own.
        program.environment = ["HOME": String(cString: getpwuid(getuid()).pointee.pw_dir)]
        program.standardInput = input
        program.standardOutput = output
        try program.run()
        // This side's copies would keep the pipes open after the program has ended.
        try? input.fileHandleForReading.close()
        try? output.fileHandleForWriting.close()
        let source = output.fileHandleForReading
        Thread.detachNewThread { [weak self] in
            while let text = Self.next(from: source) {
                queue.async { self?.receive(text) }
            }
            queue.async { self?.end() }
        }
        endIfForgotten(after: 60)
    }

    /// The next message: four bytes with its length, and then the text.
    private static func next(from source: FileHandle) -> String? {
        guard let head = exactly(4, from: source) else { return nil }
        let length = head.withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }
        return exactly(Int(length), from: source).map { String(decoding: $0, as: UTF8.self) }
    }

    private static func exactly(_ count: Int, from source: FileHandle) -> Data? {
        var bytes = Data()
        while bytes.count < count {
            guard let more = try? source.read(upToCount: count - bytes.count), !more.isEmpty else { return nil }
            bytes.append(more)
        }
        return bytes
    }

    func send(_ text: String) -> Bool {
        var bytes = withUnsafeBytes(of: UInt32(text.utf8.count)) { Data($0) }
        bytes.append(contentsOf: text.utf8)
        return (try? input.fileHandleForWriting.write(contentsOf: bytes)) != nil
    }

    /// Answers with what has arrived, as soon as there is something.
    func wait(_ longest: Double, _ silence: Double, _ reply: @escaping (Connections.Answer) -> Void) {
        waiting?(["messages": [String]()])
        waits += 1
        waiting = { [weak self] answer in
            self?.waiting = nil
            reply(answer)
            self?.endIfForgotten(after: silence)
        }
        if !arrived.isEmpty { return handOver() }
        let this = waits
        queue.asyncAfter(deadline: .now() + longest) { [weak self] in
            if self?.waits == this { self?.handOver() }
        }
    }

    private func receive(_ text: String) {
        arrived.append(text)
        handOver()
    }

    private func handOver() {
        guard let waiting else { return }
        var size = 0
        let count = arrived.prefix { text in
            size += text.utf8.count
            return size <= Self.mostAtOnce
        }.count
        let some = Array(arrived.prefix(max(count, min(1, arrived.count))))
        arrived.removeFirst(some.count)
        waiting(["messages": some])
    }

    private func endIfForgotten(after silence: Double) {
        let this = waits
        queue.asyncAfter(deadline: .now() + silence) { [weak self] in
            // The program ends when nothing can come any more.
            if self?.waits == this { try? self?.input.fileHandleForWriting.close() }
        }
    }

    private func end() {
        waiting?(["closed": true])
        ended()
    }
}
