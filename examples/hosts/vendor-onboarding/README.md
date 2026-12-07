# 厂商小程序接入 / Vendor mini-program hosts

两个示例使用同一份 portable pack。小程序调用 `company.getProfile`，Android 和 iOS 宿主各自注册方法，成功时返回 `{ "displayName": "…" }`，拒绝时返回宿主权限错误。接入业务时，把示例返回值替换为宿主经过授权的业务数据。

Both hosts use the same portable pack. The mini-program calls `company.getProfile`. Each host registers the method before loading the pack and returns a display name or a permission error. Replace the sample response with data from your host application.

## Android

使用 JDK 17、Gradle 8.13、Android SDK 36 和 API 26+ 的设备或模拟器。示例从 Maven Central 获取 Android SDK `0.1.0-preview.7.2`，构建时把指定的 pack 放进应用资源。

Use JDK 17, Gradle 8.13, Android SDK 36, and an API 26+ device or emulator. The project resolves the Android SDK from Maven Central and bundles the specified pack.

```sh
gradle -p android assembleDebug -PportablePack=/absolute/path/to/portable-pack
adb -s <serial> install -r android/build/outputs/apk/debug/VendorMiniProgram-debug.apk
adb -s <serial> shell am start -n dev.weapp.vendor/.MainActivity
```

## iOS

从核心 Release 获取 `ios-sdk-0.1.0-preview.7.2-ios-universal.tar.gz` 和 `SHA256SUMS`。核对 SHA-256 后解包到名为 `WeappContainer` 的目录。准备脚本复用 SDK 仓库的 UIKit consumer 项目生成器。 [核心 Release / Core release](https://github.com/weapp-container/weapp-container/releases/tag/runtime-v0.1.0-preview.7.2)

Download the iOS SDK and checksum from the core release. Verify the archive before extracting it into a directory named `WeappContainer`. From this directory, generate and open a UIKit app.

```sh
node prepare-ios.mjs /absolute/path/to/WeappContainer /absolute/path/to/portable-pack /absolute/path/to/ios-demo
open /absolute/path/to/ios-demo/SDKConsumer.xcodeproj
```

Choose an iOS Simulator in Xcode and run the `SDKConsumer` scheme. If you use a source checkout, initialize the `sdk/ios` submodule for the project generator.

## 体验步骤 / Try the host integration

1. Tap the profile button in the mini-program. Check for **Android host** or **iOS host**.
2. Tap **Reject profile** in the native toolbar. Tap the profile button again and check for **Profile access denied**.
3. Switch back to **Allow profile** and tap **重试** in the mini-program. Background and resume the app, then use **Reopen** to verify a fresh session.
4. Tap **Return to host** and wait for **Native host**. Use **Reopen** to start a new session from the same pack.

小游戏也使用同样的接入方式。使用包含 schema v4 原生呈现支持的 SDK 构建，在 Android 加 `-PweappSdkRepository=/abs/path/maven`，在 iOS 将对应 Swift SDK 目录传给 `prepare-ios.mjs`。打开游戏后验证触摸，再返回原生宿主并重新打开。

The same integration accepts mini-game packs with an SDK build that supports native schema v4 presentation. Supply its local Maven repository with `-PweappSdkRepository=/abs/path/maven` on Android or pass its Swift package directory to `prepare-ios.mjs` on iOS. Test touch input, return to the native host, and reopen the game.

在同一个宿主中测试两个 pack 时，Android 额外传入 `-PsecondaryPortablePack=/abs/path/to/second-pack`，iOS 在输出目录参数后追加第二份 pack 的路径。点击 **Switch pack** 会关闭当前会话，然后使用独立的存储键打开另一份 pack。点击 **Reopen** 会重新打开当前选中的 pack。

To try two packs in the same host, pass `-PsecondaryPortablePack=/abs/path/to/second-pack` on Android or append the second pack path after the output-directory argument on iOS. **Switch pack** closes the current session and opens the other pack under its own storage key. **Reopen** opens the selected pack again.
