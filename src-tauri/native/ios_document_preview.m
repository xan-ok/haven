#import <QuickLook/QuickLook.h>
#import <UIKit/UIKit.h>

static NSURL *previewDirectory(void) {
    return [[NSURL fileURLWithPath:NSTemporaryDirectory() isDirectory:YES]
        URLByAppendingPathComponent:@"app.haven.document-preview" isDirectory:YES];
}

bool haven_document_preview_cleanup(void) {
    NSError *error = nil;
    if ([NSFileManager.defaultManager removeItemAtURL:previewDirectory() error:&error]) return true;
    return [error.domain isEqualToString:NSCocoaErrorDomain] && error.code == NSFileNoSuchFileError;
}

@class HavenDocumentNavigation;

@interface HavenDocumentPreview : NSObject <QLPreviewControllerDataSource, QLPreviewControllerDelegate>
@property(nonatomic, strong) NSURL *document;
@property(nonatomic, weak) QLPreviewController *quickLook;
@property(nonatomic, weak) HavenDocumentNavigation *navigation;
- (void)closePreview;
- (void)discardPreview;
- (void)watchScene:(UIWindowScene *)scene;
@end

@interface HavenDocumentNavigation : UINavigationController
@property(nonatomic, strong) HavenDocumentPreview *previewOwner;
@property(nonatomic, strong) UINavigationBar *havenBar;
@end

@implementation HavenDocumentNavigation
- (void)setNavigationBarHidden:(BOOL)hidden animated:(BOOL)animated {
    // Use Haven's control bar, so the system cannot add unsupported Share or Edit items.
    [super setNavigationBarHidden:YES animated:NO];
}

- (void)setToolbarHidden:(BOOL)hidden animated:(BOOL)animated {
    [super setToolbarHidden:YES animated:NO];
}

- (void)viewDidLoad {
    [super viewDidLoad];
    [self setNavigationBarHidden:YES animated:NO];
    [self setToolbarHidden:YES animated:NO];

    UINavigationBar *bar = [[UINavigationBar alloc] init];
    self.havenBar = bar;
    UINavigationBarAppearance *appearance = [[UINavigationBarAppearance alloc] init];
    [appearance configureWithOpaqueBackground];
    appearance.backgroundColor = [UIColor colorWithRed:0.051 green:0.078 blue:0.102 alpha:1];
    appearance.titleTextAttributes = @{NSForegroundColorAttributeName: UIColor.whiteColor};
    bar.standardAppearance = appearance;
    bar.scrollEdgeAppearance = appearance;
    bar.tintColor = UIColor.whiteColor;
    bar.translatesAutoresizingMaskIntoConstraints = NO;
    UINavigationItem *item = [[UINavigationItem alloc] initWithTitle:@"只读预览"];
    item.leftBarButtonItem =
        [[UIBarButtonItem alloc] initWithTitle:@"关闭" style:UIBarButtonItemStylePlain
            target:self action:@selector(closeDocumentPreview)];
    bar.items = @[item];
    [self.view addSubview:bar];
    [NSLayoutConstraint activateConstraints:@[
        [bar.topAnchor constraintEqualToAnchor:self.view.safeAreaLayoutGuide.topAnchor],
        [bar.leadingAnchor constraintEqualToAnchor:self.view.leadingAnchor],
        [bar.trailingAnchor constraintEqualToAnchor:self.view.trailingAnchor],
        [bar.heightAnchor constraintEqualToConstant:44],
    ]];
    self.topViewController.additionalSafeAreaInsets = UIEdgeInsetsMake(44, 0, 0, 0);
}

- (void)closeDocumentPreview {
    [self.previewOwner closePreview];
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    if (self.havenBar.superview == self.view) [self.view bringSubviewToFront:self.havenBar];
}

- (void)viewDidDisappear:(BOOL)animated {
    [super viewDidDisappear:animated];
    if (self.isBeingDismissed) [self.previewOwner discardPreview];
}
@end

static __weak HavenDocumentPreview *activePreview;

@implementation HavenDocumentPreview
- (void)watchScene:(UIWindowScene *)scene {
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(sceneDeactivated:)
        name:UISceneWillDeactivateNotification object:scene];
}

- (void)sceneDeactivated:(NSNotification *)notification {
    if (notification.object) [self closePreview];
}

- (NSInteger)numberOfPreviewItemsInPreviewController:(QLPreviewController *)controller {
    return self.document ? 1 : 0;
}

- (id<QLPreviewItem>)previewController:(QLPreviewController *)controller previewItemAtIndex:(NSInteger)index {
    return self.document;
}

- (QLPreviewItemEditingMode)previewController:(QLPreviewController *)controller editingModeForPreviewItem:(id<QLPreviewItem>)item {
    return QLPreviewItemEditingModeDisabled;
}

- (BOOL)previewController:(QLPreviewController *)controller shouldOpenURL:(NSURL *)url forPreviewItem:(id<QLPreviewItem>)item {
    return NO;
}

- (void)closePreview {
    HavenDocumentNavigation *navigation = self.navigation;
    UIViewController *host = navigation.presentingViewController;
    navigation.view.hidden = YES;
    [self discardPreview];
    [host dismissViewControllerAnimated:NO completion:nil];
}

- (void)previewControllerDidDismiss:(QLPreviewController *)controller {
    [self discardPreview];
}

- (void)discardPreview {
    [NSNotificationCenter.defaultCenter removeObserver:self];
    if (!self.document) return;
    NSURL *directory = self.document.URLByDeletingLastPathComponent;
    self.document = nil;
    self.quickLook.dataSource = nil;
    self.quickLook.delegate = nil;
    self.quickLook = nil;
    if (activePreview == self) activePreview = nil;
    [NSFileManager.defaultManager removeItemAtURL:directory error:NULL];
}

- (void)dealloc {
    [NSNotificationCenter.defaultCenter removeObserver:self];
    if (self.document) [NSFileManager.defaultManager removeItemAtURL:self.document.URLByDeletingLastPathComponent error:NULL];
}
@end

void haven_document_preview_close(void) {
    if (NSThread.isMainThread) [activePreview closePreview];
}

void haven_document_preview_release(void *staged, bool discard) {
    @autoreleasepool {
        NSURL *url = (__bridge_transfer NSURL *)staged;
        if (discard && url) [NSFileManager.defaultManager removeItemAtURL:url.URLByDeletingLastPathComponent error:NULL];
    }
}

void *haven_document_preview_stage(const uint8_t *bytes, size_t length, const char *extension) {
    @autoreleasepool {
        if (!length) return NULL;
        NSString *suffix = [NSString stringWithUTF8String:extension];
        if (![@[@"docx", @"xlsx", @"pptx"] containsObject:suffix]) return NULL;

        NSFileManager *manager = NSFileManager.defaultManager;
        NSURL *root = previewDirectory();
        NSDictionary *attributes = @{NSFilePosixPermissions: @0700, NSFileProtectionKey: NSFileProtectionComplete};
        if (![manager createDirectoryAtURL:root withIntermediateDirectories:YES attributes:attributes error:NULL] ||
            ![root setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:NULL]) return NULL;
        NSURL *directory = [root URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
        if (![manager createDirectoryAtURL:directory withIntermediateDirectories:NO attributes:attributes error:NULL]) return NULL;
        NSURL *url = [directory URLByAppendingPathComponent:[@"文档" stringByAppendingPathExtension:suffix]];
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
        if (![data writeToURL:url options:NSDataWritingAtomic | NSDataWritingFileProtectionComplete error:NULL] ||
            ![manager setAttributes:@{NSFilePosixPermissions: @0600} ofItemAtPath:url.path error:NULL]) {
            [manager removeItemAtURL:directory error:NULL];
            return NULL;
        }
        return (__bridge_retained void *)url;
    }
}

bool haven_document_preview_open(void *webview, void *staged) {
    @autoreleasepool {
        if (!NSThread.isMainThread || !webview || !staged || activePreview) return false;
        UIWindow *window = ((__bridge UIView *)webview).window;
        UIWindowScene *scene = window.windowScene;
        UIViewController *host = window.rootViewController;
        NSURL *url = (__bridge NSURL *)staged;
        if (!host || host.presentedViewController || scene.activationState != UISceneActivationStateForegroundActive ||
            ![QLPreviewController canPreviewItem:url]) return false;

        HavenDocumentPreview *preview = [[HavenDocumentPreview alloc] init];
        preview.document = url;
        [preview watchScene:scene];
        QLPreviewController *quickLook = [[QLPreviewController alloc] init];
        quickLook.dataSource = preview;
        quickLook.delegate = preview;
        preview.quickLook = quickLook;
        HavenDocumentNavigation *navigation = [[HavenDocumentNavigation alloc] initWithRootViewController:quickLook];
        navigation.previewOwner = preview;
        preview.navigation = navigation;
        navigation.overrideUserInterfaceStyle = UIUserInterfaceStyleDark;
        navigation.modalPresentationStyle = UIModalPresentationOverFullScreen;
        navigation.modalInPresentation = YES;
        activePreview = preview;
        [host presentViewController:navigation animated:NO completion:nil];
        return true;
    }
}
