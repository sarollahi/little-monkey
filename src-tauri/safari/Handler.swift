import Foundation
import SafariServices

/// Safari calls this once for each message of the extension's JavaScript, which
/// gets one answer. `safari.js` of the extension is the other side.
final class SafariWebExtensionHandler: NSObject, NSExtensionRequestHandling {
    func beginRequest(with context: NSExtensionContext) {
        let item = context.inputItems.first as? NSExtensionItem
        let message = item?.userInfo?[SFExtensionMessageKey] as? [String: Any]
        Connections.shared.answer(message ?? [:]) { answer in
            let reply = NSExtensionItem()
            reply.userInfo = [SFExtensionMessageKey: answer]
            context.completeRequest(returningItems: [reply], completionHandler: nil)
        }
    }
}
