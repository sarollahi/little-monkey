public enum ShopError: Error {
    case empty
}

public func total(_ prices: [Int]) throws -> Int {
    guard !prices.isEmpty else { throw ShopError.empty }
    return prices.reduce(0, +)
}
