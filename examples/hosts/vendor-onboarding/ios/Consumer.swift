import UIKit
import WeappContainer

@main final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(_ application: UIApplication, configurationForConnecting connectingSceneSession: UISceneSession, options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let configuration = UISceneConfiguration(name: nil, sessionRole: connectingSceneSession.role)
        configuration.delegateClass = SceneDelegate.self
        return configuration
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private let host = VendorHost()

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        self.window = window
        window.makeKeyAndVisible()
    }

    func sceneDidEnterBackground(_ scene: UIScene) { host.setForeground(false) }
    func sceneDidBecomeActive(_ scene: UIScene) { host.setForeground(true) }
    func sceneDidDisconnect(_ scene: UIScene) {
        Task { try await host.close() }
    }
}

@MainActor final class VendorHost: UIViewController {
    private enum Pack: String {
        case primary
        case secondary

        var storageKey: String { self == .primary ? "vendor-demo" : "vendor-demo-secondary" }
    }

    private var session: WeappContainerSession?
    private var surface: WeappContainerView?
    private let content = UIView()
    private let status = UILabel()
    private var rejectProfile = false
    private var busy = false
    private var foreground = false
    private var pack = Pack.primary
    private let packRoot = Bundle.main.bundleURL.appendingPathComponent("portable-pack", isDirectory: true)
    private lazy var hasSecondaryPack = FileManager.default.fileExists(
        atPath: packRoot.appendingPathComponent("secondary/manifest.json").path
    )

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        status.accessibilityIdentifier = "host-status"
        let rejection = UIButton(type: .system)
        rejection.setTitle("Reject profile", for: .normal)
        rejection.addAction(UIAction { [weak self, weak rejection] _ in
            guard let self else { return }
            rejectProfile.toggle()
            rejection?.setTitle(rejectProfile ? "Allow profile" : "Reject profile", for: .normal)
        }, for: .touchUpInside)
        let reopen = UIButton(type: .system)
        reopen.setTitle("Reopen", for: .normal)
        reopen.addAction(UIAction { [weak self] _ in self?.open() }, for: .touchUpInside)
        let exit = UIButton(type: .system)
        exit.setTitle("Return to host", for: .normal)
        exit.addAction(UIAction { [weak self] _ in self?.returnToHost() }, for: .touchUpInside)
        let buttons = UIStackView(arrangedSubviews: [reopen, rejection, exit])
        buttons.distribution = .fillEqually
        let layout = UIStackView(arrangedSubviews: [buttons])
        if hasSecondaryPack {
            let switchPack = UIButton(type: .system)
            switchPack.setTitle("Switch pack", for: .normal)
            switchPack.addAction(UIAction { [weak self] _ in
                guard let self else { return }
                open(pack == .primary ? .secondary : .primary)
            }, for: .touchUpInside)
            layout.addArrangedSubview(switchPack)
        }
        layout.addArrangedSubview(status)
        layout.addArrangedSubview(content)
        layout.axis = .vertical
        layout.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(layout)
        NSLayoutConstraint.activate([
            layout.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            layout.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            layout.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            layout.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            buttons.heightAnchor.constraint(equalToConstant: 44),
        ])
        open()
    }

    private func open(_ target: Pack? = nil) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                try await close()
                if let target { pack = target }
                status.text = "Loading"
                let next = WeappContainerSession(configuration: .init(storageKey: pack.storageKey))
                try next.registerHostMethod("company.getProfile") { [weak self] _ in
                    guard let self else { throw WeappHostError(code: .cancelled, message: "Host closed") }
                    if self.rejectProfile {
                        self.status.text = "Profile rejected"
                        throw WeappHostError(code: .permissionDenied, message: "Profile access denied")
                    }
                    self.status.text = "Profile returned"
                    return .object(["displayName": .string("iOS host")])
                }
                let surface = try WeappContainerView(session: next)
                surface.accessibilityIdentifier = "mini-program"
                surface.isAccessibilityElement = true
                session = next
                self.surface = surface
                surface.frame = content.bounds
                surface.autoresizingMask = [.flexibleWidth, .flexibleHeight]
                content.addSubview(surface)
                let directory = hasSecondaryPack ? packRoot.appendingPathComponent(pack.rawValue) : packRoot
                try await next.load(packURL: directory)
                try next.setForeground(foreground)
                if session === next { status.text = "Ready" }
            } catch {
                try? await close()
                status.text = error.localizedDescription
            }
        }
    }

    func setForeground(_ active: Bool) {
        foreground = active
        try? session?.setForeground(active)
    }

    private func returnToHost() {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            do {
                try await close()
                status.text = "Native host"
            } catch {
                status.text = error.localizedDescription
            }
        }
    }

    func close() async throws {
        let retiring = surface
        surface = nil
        session = nil
        defer { retiring?.removeFromSuperview() }
        try await retiring?.close()
    }
}
