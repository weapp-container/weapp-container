import UIKit
import WeappContainer

@main final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(_ application: UIApplication, configurationForConnecting session: UISceneSession, options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let configuration = UISceneConfiguration(name: nil, sessionRole: session.role)
        configuration.delegateClass = SceneDelegate.self
        return configuration
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private let host = ProjectViewController()

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        self.window = window
        window.makeKeyAndVisible()
    }

    func sceneDidBecomeActive(_ scene: UIScene) { host.setForeground(true) }
    func sceneDidEnterBackground(_ scene: UIScene) { host.setForeground(false) }
    func sceneDidDisconnect(_ scene: UIScene) { host.retire() }
}

@MainActor final class ProjectViewController: UIViewController {
    private var session: WeappContainerSession?
    private var surface: WeappContainerView?
    private var load: Task<Void, Never>?
    private var foreground = false
    private let status = UILabel()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        status.translatesAutoresizingMaskIntoConstraints = false
        status.text = "Loading…"
        status.numberOfLines = 0
        status.textAlignment = .center
        status.accessibilityIdentifier = "project-status"
        view.addSubview(status)
        NSLayoutConstraint.activate([
            status.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            status.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            status.widthAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.widthAnchor, multiplier: 0.9),
        ])
        load = Task { [weak self] in await self?.open() }
    }

    private func open() async {
        do {
            guard let pack = Bundle.main.url(forResource: "portable-pack", withExtension: nil) else {
                status.text = "Project resources are missing"
                return
            }
            let current = WeappContainerSession(configuration: .init(storageKey: "standalone"))
            let surface = try WeappContainerView(session: current)
            self.session = current
            self.surface = surface
            surface.accessibilityIdentifier = "project-surface"
            surface.translatesAutoresizingMaskIntoConstraints = false
            view.insertSubview(surface, belowSubview: status)
            NSLayoutConstraint.activate([
                surface.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
                surface.leadingAnchor.constraint(equalTo: view.leadingAnchor),
                surface.trailingAnchor.constraint(equalTo: view.trailingAnchor),
                surface.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor),
            ])
            try await current.load(packURL: pack)
            guard !Task.isCancelled, session === current else { return }
            try current.setForeground(foreground)
            status.isHidden = true
        } catch {
            if !Task.isCancelled { status.text = error.localizedDescription }
        }
    }

    func setForeground(_ active: Bool) {
        foreground = active
        try? session?.setForeground(active)
    }

    func retire() {
        load?.cancel()
        load = nil
        let retiring = surface
        session = nil
        surface = nil
        Task {
            defer { retiring?.removeFromSuperview() }
            try? await retiring?.close()
        }
    }
}
