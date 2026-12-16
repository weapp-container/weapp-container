# 插件与支付

[English](plugin-payment-boundary.en.md)

宿主自行完成插件成交和小程序收款。Weapp Container 不创建订单、不验证付款、不保存商户密钥，也不内置微信或支付宝 SDK。本页记录现有注册边界。它不是法律意见；作者和宿主是否有权收款，由他们自己的牌照和合同决定。核心仓库保持 Apache-2.0。

<a id="paid-plugins"></a>
## 卖插件

作者用自己的公司收款，例如合同、发票或自己的商户号。用户得到的是一份由宿主链接的插件包。DevTools 不提供购买流程。

宿主在配置宿主服务和 `app.init` 之前调用 `register_plugin`。晚于这个时点注册会被拒绝，错误为 `plugins must be registered before host services and app.init`。插件由宿主编译进嵌入二进制；运行时只接受已经注册的受信插件。入口见 [`HostSession::register_plugin`](../crates/container-host-common/src/lib_modules/host_session_implementation_from_manifest_json.rs) 和 [`Session::register_plugin`](../crates/container-runtime/src/session_dispatch.rs)。

插件 API 使用 `weappContainer.plugin.<id>.*`，组件命名空间使用 `plugin://<id>/`。清单由 [`@weapp-container/plugin-contract`](../packages/plugin-contract/src/index.ts) 校验。授权检查放在宿主或插件自己的代码里，发生在 `register_plugin` 之前。运行时只看到这个插件是否已经注册。未注册的 API 不进入插件能力表，也不会被记成一笔未付款。

`plugin://` 页面路由的所有权尚未实现。把路由改写到带 `://` 的目标会返回 `UnsupportedCapability`，消息为 `plugin route ownership is not implemented`。购买插件不会打开这条路由。

付费制品使用自己的许可证。核心运行时继续按 Apache-2.0 分发。

<a id="host-payment"></a>
## 小程序支付

`wx.requestPayment` 和 `weappContainer.payment.request` 只转给宿主已经配置的渠道。没有渠道时，这两个 API 不注册。

鸿蒙参考宿主在渠道数组为空时不注册支付 API。每个 `HarmonyNativePaymentChannel` 声明渠道、产品和 launch kind，并调用对应的官方 SDK。`pay` 在该次 SDK 操作的真实终态回调时结束，包括取消和错误；打开外部页面本身不算支付成功。调用方传入受信任的 `orderId`，可以另带 `timeout`。访客签名和其他字段会被拒绝。适配器向宿主后端读取绑定到当前应用、用户和 epoch 的订单；钱包回调之后继续向同一订单查询，直到后端报告 `paid`。取消等待不会撤销已经提交的交易。超时后先查询原订单，再决定是否另开一笔。规则见 [鸿蒙参考宿主](../examples/hosts/harmony/REFERENCE_HOST.md#explicit-payment-channels)。

Web 宿主把回调传给 `BrowserHostServices` 的 `payment` 对象：`requestLegacy` 对应 `wx.requestPayment`，`request` 对应 `weappContainer.payment.request`。回调不是函数时，对应 API 不注册。默认构造不包含 `wx.requestPayment`，[`browser-host-services.test.mjs`](../examples/hosts/web-wasm/browser-host-services.test.mjs) 断言了这一点。注册位置见 [`browser-host-services.mjs`](../examples/hosts/web-wasm/browser-host-services.mjs)。

支付插件是宿主应用链接的库，不是运行时内置模块。它可以做两件彼此独立的事：在启动前 `register_plugin`，以及向宿主支付入口提供 channel。小程序仍调用 `wx.requestPayment`，不改走 `weappContainer.plugin.<id>.*`。

没有支付牌照或商户号的宿主，自己接入已有资质的渠道，或者保持支付 API 不注册。容器不代替他们收款。

<a id="out-of-scope"></a>
## 容器不承担的事项

下列事项留在作者或宿主自己的系统里，本仓库不实现：

- 容器内收银台，以及插件市场扣款
- 代持商户密钥、支付 SDK 凭据或钱包回调
- 用访客签名、客户端结果或钱包成功把订单标成已支付
- 许可证服务器、支付回调或设备锁
