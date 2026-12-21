import UIKit

@_silgen_name("harness_run_self_test")
func harness_run_self_test(_ uiView: UnsafeMutableRawPointer?) -> Int32

@_silgen_name("harness_begin_session")
func harness_begin_session(
    _ uiView: UnsafeMutableRawPointer?,
    _ contentKind: Int32,
    _ actionKind: Int32,
    _ multiline: Bool
) -> Int32

@_silgen_name("harness_poll_keyboard_height")
func harness_poll_keyboard_height() -> Int32

@_silgen_name("harness_end_session")
func harness_end_session()

final class HarnessViewController: UIViewController {
    let label = UILabel()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        label.text = "ios-text-input Simulator Harness"
        label.textAlignment = .center
        label.numberOfLines = 0
        label.frame = CGRect(x: 20, y: 100, width: view.bounds.width - 40, height: 120)
        label.autoresizingMask = [.flexibleWidth]
        view.addSubview(label)
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    let vc = HarnessViewController()
    private var started = false

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene else { return }
        let win = UIWindow(windowScene: windowScene)
        win.rootViewController = vc
        win.makeKeyAndVisible()
        self.window = win
    }

    func sceneDidBecomeActive(_ scene: UIScene) {
        guard !started else { return }
        started = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) {
            self.runVerificationSuite()
        }
    }

    private func runVerificationSuite() {
        let hostPtr = Unmanaged.passUnretained(vc.view).toOpaque()

        // 1. In-process UIKit UITextInput / UIKeyInput / tokenizer / set_state self-test.
        let selfRc = harness_run_self_test(hostPtr)
        fflush(stdout)
        guard selfRc == 0 else {
            fputs("HARNESS_FAIL self_test rc=\(selfRc)\n", stderr)
            fflush(stderr)
            exit(1)
        }

        // 2. Live Text + Search keyboard session: verify hit-testing passes through
        //    the hidden view and UIKeyboard notifications report non-zero occlusion.
        let beginRc = harness_begin_session(hostPtr, 0, 5, false)
        fflush(stdout)
        guard beginRc == 0 else {
            fputs("HARNESS_FAIL begin_session rc=\(beginRc)\n", stderr)
            fflush(stderr)
            exit(2)
        }

        // Verify the hidden input subview does not intercept hit-testing at (0.5, 0.5).
        let hit = vc.view.hitTest(CGPoint(x: 0.5, y: 0.5), with: nil)
        if hit !== vc.view {
            fputs(
                "HARNESS_FAIL hidden input view intercepted hitTest: \(String(describing: hit))\n",
                stderr
            )
            fflush(stderr)
            exit(3)
        }
        print("HARNESS_HITTEST_PASS")
        fflush(stdout)

        vc.label.text = "Session active (Text + Search)"

        // Poll after keyboard presentation animation completes.
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) {
            let kbHeight = harness_poll_keyboard_height()
            print("HARNESS_KB_HEIGHT \(kbHeight)")
            fflush(stdout)
            guard kbHeight > 0 else {
                fputs("HARNESS_FAIL expected keyboard height > 0, got \(kbHeight)\n", stderr)
                fflush(stderr)
                exit(4)
            }

            // 3. End session and verify clean teardown.
            harness_end_session()
            fflush(stdout)
            self.vc.label.text = "Session ended"

            DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
                // 4. Verify second session (Email + Send) cycles cleanly after end().
                let rc2 = harness_begin_session(hostPtr, 4, 6, false)
                fflush(stdout)
                guard rc2 == 0 else {
                    fputs("HARNESS_FAIL second session rc=\(rc2)\n", stderr)
                    fflush(stderr)
                    exit(5)
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
                    let kb2 = harness_poll_keyboard_height()
                    print("HARNESS_KB2_HEIGHT \(kb2)")
                    harness_end_session()
                    print("HARNESS_ALL_PASS")
                    fflush(stdout)
                    exit(0)
                }
            }
        }
    }
}

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        configurationForConnecting connectingSceneSession: UISceneSession,
        options: UIScene.ConnectionOptions
    ) -> UISceneConfiguration {
        let cfg = UISceneConfiguration(
            name: "Default Configuration",
            sessionRole: connectingSceneSession.role
        )
        cfg.delegateClass = SceneDelegate.self
        return cfg
    }
}
