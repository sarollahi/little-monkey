import SwiftUI

@main
struct ShopApp: App {
    var body: some Scene {
        WindowGroup { Text("Shop") }
    }
}

func label(_ price: Int) -> String { "Pay \(price)" }
