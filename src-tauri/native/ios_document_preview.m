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

@interface HavenDocumentPreview : UIViewController <QLPreviewControllerDataSource, QLPreviewControllerDelegate>
@property(nonatomic, strong) NSURL *document;
@property(nonatomic, strong) QLPreviewController *quickLook;
@end

static __weak HavenDocumentPreview *activePreview;

@implementation HavenDocumentPreview
- (void)viewDidLoad {
    [super viewDidLoad];
    self.title = @"只读预览";
    self.view.backgroundColor = UIColor.blackColor;
    self.navigationItem.leftBarButtonItem =
        [[UIBarButtonItem alloc] initWithTitle:@"关闭" style:UIBarButtonItemStylePlain target:self action:@selector(closePreview)];
    self.quickLook = [[QLPreviewController alloc] init];
    self.quickLook.dataSource = self;
    self.quickLook.delegate = self;
    [self addChildViewController:self.quickLook];
    UIView *preview = self.quickLook.view;
    preview.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:preview];
    UILayoutGuide *safe = self.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [preview.topAnchor constraintEqualToAnchor:safe.topAnchor],
        [preview.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor],
        [preview.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
        [preview.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
    ]];
    [self.quickLook didMoveToParentViewController:self];
}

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
    self.view.hidden = YES;
    [self discardPreview];
    [self dismissViewControllerAnimated:NO completion:nil];
}

- (void)viewDidDisappear:(BOOL)animated {
    [super viewDidDisappear:animated];
    if (self.isBeingDismissed || self.navigationController.isBeingDismissed) [self discardPreview];
}

- (void)discardPreview {
    [NSNotificationCenter.defaultCenter removeObserver:self];
    if (!self.document) return;
    [self.quickLook willMoveToParentViewController:nil];
    self.quickLook.dataSource = nil;
    self.quickLook.delegate = nil;
    [self.quickLook.view removeFromSuperview];
    [self.quickLook removeFromParentViewController];
    self.quickLook = nil;
    NSURL *directory = self.document.URLByDeletingLastPathComponent;
    self.document = nil;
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
        UINavigationController *navigation = [[UINavigationController alloc] initWithRootViewController:preview];
        navigation.overrideUserInterfaceStyle = UIUserInterfaceStyleDark;
        navigation.modalPresentationStyle = UIModalPresentationOverFullScreen;
        navigation.modalInPresentation = YES;
        activePreview = preview;
        [host presentViewController:navigation animated:NO completion:nil];
        return true;
    }
}
