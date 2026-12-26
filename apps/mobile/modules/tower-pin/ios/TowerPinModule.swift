import CryptoKit
import ExpoModulesCore
import Foundation
import Security

/// URLSessionDelegate that pins the exact SHA-256 fingerprint of the leaf DER certificate.
/// Never trusts arbitrary self-signed certificates: any mismatch or missing cert cancels.
private final class TowerPinDelegate: NSObject, URLSessionDelegate {
  let expectedHex: String

  init(expectedHex: String) {
    self.expectedHex = expectedHex
      .replacingOccurrences(of: ":", with: "")
      .replacingOccurrences(of: " ", with: "")
      .lowercased()
  }

  func urlSession(
    _ session: URLSession,
    didReceive challenge: URLAuthenticationChallenge,
    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
  ) {
    guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
          let serverTrust = challenge.protectionSpace.serverTrust,
          let chain = SecTrustCopyCertificateChain(serverTrust) as? [SecCertificate],
          let leaf = chain.first else {
      completionHandler(.cancelAuthenticationChallenge, nil)
      return
    }

    let der = SecCertificateCopyData(leaf) as Data
    let digest = SHA256.hash(data: der)
    let actualHex = digest.map { String(format: "%02x", $0) }.joined()

    guard actualHex.count == 64, expectedHex.count == 64, ctEqual(actualHex, expectedHex) else {
      completionHandler(.cancelAuthenticationChallenge, nil)
      return
    }

    completionHandler(.useCredential, URLCredential(trust: serverTrust))
  }

  private func ctEqual(_ a: String, _ b: String) -> Bool {
    let ab = Array(a.utf8)
    let bb = Array(b.utf8)
    guard ab.count == bb.count else { return false }
    var diff: UInt8 = 0
    for i in 0..<ab.count {
      diff |= ab[i] ^ bb[i]
    }
    return diff == 0
  }
}

public class TowerPinModule: Module {
  public func definition() -> ModuleDefinition {
    Name("TowerPin")

    AsyncFunction("pinnedFetch") { (
      urlString: String,
      method: String,
      headers: [String: String],
      body: String?,
      fingerprint: String,
      timeoutMs: Double,
      promise: Promise
    ) in
      guard let url = URL(string: urlString) else {
        promise.reject("INVALID_URL", "Invalid URL: \(urlString)")
        return
      }

      var req = URLRequest(url: url)
      req.httpMethod = method
      req.timeoutInterval = max(1.0, timeoutMs / 1000.0)
      for (k, v) in headers {
        req.setValue(v, forHTTPHeaderField: k)
      }
      if let body = body {
        req.httpBody = body.data(using: .utf8)
      }

      let config = URLSessionConfiguration.ephemeral
      config.timeoutIntervalForRequest = req.timeoutInterval
      let delegate = TowerPinDelegate(expectedHex: fingerprint)
      let session = URLSession(configuration: config, delegate: delegate, delegateQueue: nil)

      let task = session.dataTask(with: req) { data, response, error in
        defer { session.finishTasksAndInvalidate() }
        if let error = error {
          promise.reject("NETWORK_ERROR", error.localizedDescription)
          return
        }
        guard let http = response as? HTTPURLResponse else {
          promise.reject("INVALID_RESPONSE", "Expected HTTP response")
          return
        }
        let text = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
        promise.resolve([
          "status": http.statusCode,
          "ok": (200..<300).contains(http.statusCode),
          "body": text,
        ])
      }
      task.resume()
    }
  }
}
