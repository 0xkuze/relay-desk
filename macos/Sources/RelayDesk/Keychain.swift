import Foundation
import Security

/// The relay link carries the relay key, so it lives in the login keychain.
enum Keychain {
    private static let query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "org.relaydesk.link",
        kSecAttrAccount as String: "relay",
    ]

    static func readLink() -> String? {
        var search = query
        search[kSecReturnData as String] = true
        var item: CFTypeRef?
        guard SecItemCopyMatching(search as CFDictionary, &item) == errSecSuccess, let data = item as? Data else {
            return nil
        }
        return String(decoding: data, as: UTF8.self)
    }

    static func save(link: String) throws {
        SecItemDelete(query as CFDictionary)
        var item = query
        item[kSecValueData as String] = Data(link.utf8)
        let status = SecItemAdd(item as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw HelperError(errorDescription: "Could not save the relay link in the keychain (\(status)).")
        }
    }

    static func deleteLink() {
        SecItemDelete(query as CFDictionary)
    }
}
