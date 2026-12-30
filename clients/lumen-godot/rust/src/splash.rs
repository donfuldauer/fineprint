// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The logo at once. Godot opens its window a while before it can draw into it, so the exported
//! app for macOS shows the splash picture itself, in a window of its own above everything. The
//! loading screen of the game takes over from it. On other systems nothing here does anything.

#[cfg(target_os = "macos")]
pub use mac::{hide, show};

/// Shows the picture until [`hide`] or for a limited time.
#[cfg(not(target_os = "macos"))]
pub fn show() {}
/// Takes the picture away, if there is one.
#[cfg(not(target_os = "macos"))]
pub fn hide() {}

#[cfg(target_os = "macos")]
mod mac {
    use std::{
        ffi::{CStr, c_char, c_double, c_int, c_long, c_ulong, c_void},
        mem::transmute,
        ptr::null_mut,
        sync::atomic::{AtomicPtr, Ordering},
    };

    /// The exported app, see `export_presets.cfg`. The editor and tests have other names.
    const APP: &CStr = c"dev.fineprint.lumen.native";
    /// The boot splash of `project.godot`: same picture, same color around it.
    const PICTURE: &[u8] = include_bytes!("../../app/splash.png");
    const COLOR: [c_double; 3] = [0.02, 0.016, 0.035];
    /// The window goes after this many seconds if the game never draws. A blocked main thread keeps it.
    const LONGEST: c_double = 30.0;

    // Values of AppKit.
    /// NSWindowStyleMask: borderless, nonactivatingPanel. Only such a panel is let into the space of its
    /// own that macOS makes for a full-screen game; a plain window slides away with the desktop.
    const PANEL: c_ulong = 1 << 7;
    const BUFFERED: c_ulong = 2;
    const NO_ANIMATION: c_long = 2;
    /// NSScreenSaverWindowLevel, above the menu bar and full-screen windows.
    const ABOVE_ALL: c_long = 1000;
    /// NSWindowCollectionBehavior: canJoinAllSpaces, stationary, ignoresCycle, fullScreenAuxiliary.
    const EVERYWHERE: c_ulong = 1 | 1 << 4 | 1 << 6 | 1 << 8;

    type Id = *mut c_void;
    type Sel = *const c_void;

    /// `CGRect`: x, y, width, height. It only goes from one method to another.
    #[repr(C)]
    #[allow(dead_code)]
    struct Rect([c_double; 4]);

    #[link(name = "objc")]
    // SAFETY: these are the declarations of <objc/runtime.h> and <objc/message.h>.
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        /// Never called like this, only after a cast to the type of the method.
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    #[link(name = "QuartzCore", kind = "framework")]
    // SAFETY: nothing is declared; the block links the framework of the layers.
    unsafe extern "C" {}
    #[link(name = "AppKit", kind = "framework")]
    // SAFETY: the variable that <AppKit/NSApplication.h> declares.
    unsafe extern "C" {
        static NSApp: Id;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    // SAFETY: these are the declarations of <CoreFoundation/CFRunLoop.h> and <pthread.h>.
    unsafe extern "C" {
        static kCFRunLoopCommonModes: *const c_void;
        fn CFAbsoluteTimeGetCurrent() -> c_double;
        fn CFRunLoopGetMain() -> *mut c_void;
        fn CFRunLoopTimerCreate(
            allocator: *const c_void,
            date: c_double,
            interval: c_double,
            flags: c_ulong,
            order: c_long,
            callout: extern "C" fn(*mut c_void, *mut c_void),
            context: *mut c_void,
        ) -> *mut c_void;
        fn CFRunLoopAddTimer(run_loop: *mut c_void, timer: *mut c_void, mode: *const c_void);
        fn CFRunLoopTimerInvalidate(timer: *mut c_void);
        fn CFRelease(object: *const c_void);
        fn pthread_main_np() -> c_int;
    }

    /// Both are owned references, or null. Only the main thread uses what they point to.
    static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
    static TIMER: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

    /// Sends a message: `send!(receiver, c"selector:", argument => its type; result type)`.
    ///
    /// Expands to unsafe calls: the types must be those of the method. A receiver of null is fine
    /// and answers null or zero.
    macro_rules! send {
        ($to:expr, $name:literal $(, $arg:expr => $type:ty)* ; $result:ty) => {{
            let send = transmute::<*const (), unsafe extern "C" fn(Id, Sel $(, $type)*) -> $result>(
                objc_msgSend as *const (),
            );
            send($to, sel_registerName($name.as_ptr()) $(, $arg)*)
        }};
    }

    /// Shows the picture over the whole main screen, without an event loop and without taking the
    /// focus. Only in the exported app with a screen, and once.
    pub fn show() {
        if std::env::args_os().any(|a| a == "--headless" || a == "headless") {
            return;
        }
        // SAFETY: takes no arguments and has no conditions.
        if unsafe { pthread_main_np() } == 0 || !WINDOW.load(Ordering::Relaxed).is_null() {
            return;
        }
        // SAFETY: this is the main thread, as AppKit wants it. The pool takes everything that isn't
        // owned, and is popped once, after its last use.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            if is_app() && !NSApp.is_null() {
                open();
            }
            objc_autoreleasePoolPop(pool);
        }
    }

    /// Takes the picture away. Any number of calls is fine.
    pub fn hide() {
        // SAFETY: takes no arguments and has no conditions.
        if unsafe { pthread_main_np() } == 0 {
            return;
        }
        let timer = TIMER.swap(null_mut(), Ordering::Relaxed);
        if !timer.is_null() {
            // SAFETY: `open` left one owned reference here, and the swap made it ours alone.
            unsafe {
                CFRunLoopTimerInvalidate(timer);
                CFRelease(timer);
            }
        }
        let window = WINDOW.swap(null_mut(), Ordering::Relaxed);
        if !window.is_null() {
            // SAFETY: the main thread, with the owned reference that `open` left. The types are
            // those of the methods, and the pool is popped once.
            unsafe {
                let pool = objc_autoreleasePoolPush();
                send!(window, c"orderOut:", null_mut() => Id; ());
                send!(window, c"release"; ());
                flush();
                objc_autoreleasePoolPop(pool);
            }
        }
    }

    extern "C" fn too_late(_timer: *mut c_void, _context: *mut c_void) {
        hide();
    }

    /// Is this the exported game?
    ///
    /// # Safety
    /// Needs an autorelease pool.
    unsafe fn is_app() -> bool {
        // SAFETY: the types are those of the methods. The text lives as long as the pool.
        unsafe {
            let bundle = send!(objc_getClass(c"NSBundle".as_ptr()), c"mainBundle"; Id);
            let name = send!(bundle, c"bundleIdentifier"; Id);
            let name = send!(name, c"UTF8String"; *const c_char);
            !name.is_null() && CStr::from_ptr(name) == APP
        }
    }

    /// # Safety
    /// Needs the main thread and an autorelease pool, and `WINDOW` must be null.
    unsafe fn open() {
        // SAFETY: the types are those of the methods. A null on the way (no screen, a picture that
        // can't be read) makes the later calls do nothing, or ends it here. `PICTURE` is static, so
        // the data may point to it without a copy.
        unsafe {
            let screens = send!(objc_getClass(c"NSScreen".as_ptr()), c"screens"; Id);
            let screen = send!(screens, c"firstObject"; Id);
            let data = send!(objc_getClass(c"NSData".as_ptr()), c"dataWithBytesNoCopy:length:freeWhenDone:",
                PICTURE.as_ptr().cast() => *const c_void, PICTURE.len() as c_ulong => c_ulong, 0 => i8; Id);
            let image = send!(objc_getClass(c"NSImage".as_ptr()), c"alloc"; Id);
            let image = send!(image, c"initWithData:", data => Id; Id);
            if screen.is_null() || image.is_null() {
                return;
            }
            send!(image, c"autorelease"; Id);
            let room = frame_of(screen);
            let window = send!(objc_getClass(c"NSPanel".as_ptr()), c"alloc"; Id);
            let window = send!(window, c"initWithContentRect:styleMask:backing:defer:",
                room => Rect, PANEL => c_ulong, BUFFERED => c_ulong, 0 => i8; Id);
            if window.is_null() {
                return;
            }
            send!(window, c"setReleasedWhenClosed:", 0 => i8; ());
            send!(window, c"setAnimationBehavior:", NO_ANIMATION => c_long; ());
            send!(window, c"setLevel:", ABOVE_ALL => c_long; ());
            send!(window, c"setCollectionBehavior:", EVERYWHERE => c_ulong; ());
            send!(window, c"setIgnoresMouseEvents:", 1 => i8; ());
            send!(window, c"setHidesOnDeactivate:", 0 => i8; ());
            send!(window, c"setHasShadow:", 0 => i8; ());
            let [r, g, b] = COLOR;
            let color = send!(objc_getClass(c"NSColor".as_ptr()), c"colorWithSRGBRed:green:blue:alpha:",
                r => c_double, g => c_double, b => c_double, 1.0 => c_double; Id);
            send!(window, c"setBackgroundColor:", color => Id; ());
            // A layer with contents needs no drawing by the event loop.
            let layer = send!(objc_getClass(c"CALayer".as_ptr()), c"layer"; Id);
            let text = objc_getClass(c"NSString".as_ptr());
            // The splash of Godot covers the window too, and cuts what doesn't fit.
            let cover = send!(text, c"stringWithUTF8String:", c"resizeAspectFill".as_ptr() => *const c_char; Id);
            send!(layer, c"setContentsGravity:", cover => Id; ());
            send!(layer, c"setMasksToBounds:", 1 => i8; ());
            send!(layer, c"setContents:", image => Id; ());
            let view = send!(window, c"contentView"; Id);
            // This order makes it the layer of the view, which AppKit then doesn't draw into.
            send!(view, c"setLayer:", layer => Id; ());
            send!(view, c"setWantsLayer:", 1 => i8; ());
            send!(window, c"orderFrontRegardless"; ());
            send!(window, c"displayIfNeeded"; ());
            flush();
            WINDOW.store(window, Ordering::Relaxed);
            let timer = CFRunLoopTimerCreate(
                null_mut(),
                CFAbsoluteTimeGetCurrent() + LONGEST,
                0.0,
                0,
                0,
                too_late,
                null_mut(),
            );
            if !timer.is_null() {
                CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
                TIMER.store(timer, Ordering::Relaxed);
            }
        }
    }

    /// Hands all changes to the window server now instead of at the next turn of the event loop.
    ///
    /// # Safety
    /// Needs the main thread and an autorelease pool.
    unsafe fn flush() {
        // SAFETY: a class method without arguments or result.
        unsafe { send!(objc_getClass(c"CATransaction".as_ptr()), c"flush"; ()) }
    }

    /// # Safety
    /// `screen` must be an `NSScreen`.
    #[cfg(not(target_arch = "x86_64"))]
    unsafe fn frame_of(screen: Id) -> Rect {
        // SAFETY: the method returns a CGRect, which has the layout of `Rect`.
        unsafe { send!(screen, c"frame"; Rect) }
    }
    /// # Safety
    /// `screen` must be an `NSScreen`.
    #[cfg(target_arch = "x86_64")]
    unsafe fn frame_of(screen: Id) -> Rect {
        // SAFETY: on this processor a structure of this size comes back through memory, for which
        // the runtime has a function of its own. The compiler passes the address in the same way.
        unsafe {
            let send = transmute::<*const (), unsafe extern "C" fn(Id, Sel) -> Rect>(
                objc_msgSend_stret as *const (),
            );
            send(screen, sel_registerName(c"frame".as_ptr()))
        }
    }

    #[cfg(test)]
    mod tests {
        /// A test program is not the exported app, so nothing opens and nothing is left to close.
        #[test]
        fn only_the_exported_app_shows_the_picture() {
            super::show();
            assert!(super::WINDOW.load(super::Ordering::Relaxed).is_null());
            super::hide();
            super::hide();
        }
    }
}
