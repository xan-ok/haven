import XCTest

/// Haven iOS 核心流程 UI 测试。
///
/// 仅在本地 Xcode 工程中运行（工程由 `tauri ios init` 生成且不进入版本库），
/// 使用测试专用保险库与测试密码，不触碰任何真实用户数据。
final class CoreFlowUITests: XCTestCase {
    private let password = "HavenTestPass2026"

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    private func snapshot(_ name: String, _ app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    /// 诊断：已有保险库时的解锁页快照
    func testDumpUnlockPage() throws {
        let app = XCUIApplication()
        app.launch()
        sleep(12)
        print("=== UNLOCK TREE START ===")
        print(app.debugDescription)
        print("=== UNLOCK TREE END ===")
    }

    /// 诊断：用坐标点击进入创建页并打印可访问性树
    func testDumpCreatePage() throws {
        let app = XCUIApplication()
        app.launch()
        sleep(10)
        // 欢迎页「创建保险库」按钮：frame {{33,573},{336,40}} / 402x874
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.678)).tap()
        sleep(6)
        print("=== CREATE PAGE TREE START ===")
        print(app.debugDescription)
        print("=== CREATE PAGE TREE END ===")
    }

    /// 首次启动 → 创建保险库 → 键盘检查 → 列表 → 重启 → 解锁
    func testCreateUnlockAndListFlow() throws {
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.buttons["创建保险库"].waitForExistence(timeout: 20), "应显示创建保险库入口")
        snapshot("01-welcome", app)

        app.buttons["创建保险库"].firstMatch.tap()

        // 创建页：移动端不显示「选择位置」
        XCTAssertTrue(app.staticTexts["给抽屉上一把锁"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["选择位置"].exists, "移动端不应出现选择位置按钮")
        snapshot("02-create-page", app)

        // 键盘弹出时输入区域仍可见
        let firstSecure = app.secureTextFields.element(boundBy: 0)
        XCTAssertTrue(firstSecure.waitForExistence(timeout: 10))
        firstSecure.tap()
        XCTAssertTrue(app.keyboards.element.waitForExistence(timeout: 10), "键盘应弹出")
        XCTAssertTrue(firstSecure.isHittable, "键盘弹出后输入框仍应可点")
        snapshot("03-keyboard", app)
        firstSecure.typeText(password)

        let secondSecure = app.secureTextFields.element(boundBy: 1)
        secondSecure.tap()
        secondSecure.typeText(password)
        app.keyboards.buttons["return"].firstMatch.tap()
        sleep(1)

        // 勾选「我已了解」
        let ack = app.staticTexts.containing(
            NSPredicate(format: "label CONTAINS %@", "我已了解")
        ).firstMatch
        if ack.waitForExistence(timeout: 5) { ack.tap() }

        app.buttons["创建保险库"].firstMatch.tap()

        // 已解锁：文件列表出现导入入口
        XCTAssertTrue(app.buttons["导入文件"].waitForExistence(timeout: 60), "创建后应进入文件列表")
        snapshot("04-vault-list", app)

        // 移动端应隐藏的功能入口确实不存在
        XCTAssertFalse(app.buttons["导入文件夹"].exists, "移动端不应有文件夹导入")
        XCTAssertFalse(app.buttons["备份保险库"].exists, "移动端不应有备份入口")
        XCTAssertFalse(app.buttons["恢复保险库"].exists, "移动端不应有恢复入口")
        XCTAssertFalse(app.buttons["导出"].exists, "移动端不应有导出入口")

        // 打开系统文件选择器
        app.buttons["导入文件"].firstMatch.tap()
        sleep(6)
        snapshot("05-document-picker", app)
        let cancel = app.buttons["取消"].firstMatch
        if cancel.waitForExistence(timeout: 8) {
            cancel.tap()
        }
        sleep(2)

        // 锁定 → 解锁页
        if app.buttons["锁定"].waitForExistence(timeout: 10) {
            app.buttons["锁定"].firstMatch.tap()
        }
        sleep(3)
        snapshot("06-locked", app)

        // 重启后仍能定位保险库
        app.terminate()
        app.launch()
        let unlockField = app.secureTextFields.firstMatch
        XCTAssertTrue(unlockField.waitForExistence(timeout: 30), "重启后应停留在解锁页")
        XCTAssertFalse(app.buttons["打开其他保险库"].exists, "移动端不应有打开其他保险库")
        snapshot("07-relaunch-unlock", app)

        unlockField.tap()
        unlockField.typeText(password)
        if app.keyboards.buttons["return"].firstMatch.exists {
            app.keyboards.buttons["return"].firstMatch.tap()
        }
        let unlockButton = app.buttons["解锁"].firstMatch
        if unlockButton.waitForExistence(timeout: 5) { unlockButton.tap() }

        XCTAssertTrue(app.buttons["导入文件"].waitForExistence(timeout: 90), "解锁后应进入文件列表")
        snapshot("08-unlocked-list", app)
    }
}
