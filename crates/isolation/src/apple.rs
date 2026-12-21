//! Virtualization.framework's main queue owns every Objective-C object. Only a
//! duplicated file descriptor crosses to the blocking byte-forwarding thread.
use anyhow::{Context, Result, bail, ensure};
use block2::RcBlock;
use kithrail_isolation::Boot;
use kithrail_protocol::PORT;
use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
};
use objc2_foundation::{NSArray, NSDate, NSError, NSFileHandle, NSRunLoop, NSString, NSURL};
use objc2_virtualization::*;
use std::{
    fs::File,
    os::fd::FromRawFd,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

fn tick() {
    autoreleasepool(|_| {
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.025))
    })
}
fn wait<T>(rx: mpsc::Receiver<T>, deadline: Instant) -> Result<T> {
    loop {
        if let Ok(v) = rx.try_recv() {
            return Ok(v);
        }
        ensure!(
            Instant::now() < deadline,
            "virtualization callback deadline expired"
        );
        tick()
    }
}
fn url(path: &Path) -> Result<Retained<NSURL>> {
    Ok(NSURL::fileURLWithPath(&NSString::from_str(
        path.to_str().context("non-UTF8 image path")?,
    )))
}
pub fn run(boot: Boot) -> Result<()> {
    autoreleasepool(|_| {
        // SAFETY: invoked from the process main thread. Objects and callback
        // blocks are kept alive until stop. All framework calls use that queue.
        unsafe {
            ensure!(
                VZVirtualMachine::isSupported(),
                "Apple Virtualization unavailable"
            );
            let config = VZVirtualMachineConfiguration::new();
            config.setCPUCount(boot.cores as _);
            config.setMemorySize(boot.memory_mib as u64 * 1024 * 1024);
            let linux = VZLinuxBootLoader::initWithKernelURL(
                VZLinuxBootLoader::alloc(),
                &*url(&boot.kernel)?,
            );
            linux.setInitialRamdiskURL(Some(&*url(&boot.initrd)?));
            linux.setCommandLine(&NSString::from_str(&boot.command_line("hvc0")));
            config.setBootLoader(Some(&linux));
            let random = VZVirtioEntropyDeviceConfiguration::new();
            config.setEntropyDevices(&NSArray::<VZEntropyDeviceConfiguration>::from_slice(&[
                &random,
            ]));
            let socket = VZVirtioSocketDeviceConfiguration::new();
            config.setSocketDevices(&NSArray::<VZSocketDeviceConfiguration>::from_slice(&[
                &socket,
            ]));
            let mut disks = Vec::new();
            for (path, ro) in
                std::iter::once((&boot.disk, false)).chain(boot.tools.iter().map(|p| (p, true)))
            {
                let attachment = VZDiskImageStorageDeviceAttachment::initWithURL_readOnly_error(
                    VZDiskImageStorageDeviceAttachment::alloc(),
                    &*url(path)?,
                    ro,
                )
                .map_err(|e| anyhow::anyhow!("{e}"))?;
                let device = VZVirtioBlockDeviceConfiguration::initWithAttachment(
                    VZVirtioBlockDeviceConfiguration::alloc(),
                    &attachment,
                );
                disks.push(device.into_super());
            }
            config.setStorageDevices(&NSArray::from_retained_slice(&disks));
            let console = VZVirtioConsoleDeviceSerialPortConfiguration::new();
            // The parent opens fd 2 on /dev/null for normal boots. The Foundation
            // null object has no real file descriptor for VZ to duplicate.
            let out = NSFileHandle::fileHandleWithStandardError();
            let attach =
                VZFileHandleSerialPortAttachment::initWithFileHandleForReading_fileHandleForWriting(
                    VZFileHandleSerialPortAttachment::alloc(),
                    None,
                    Some(&out),
                );
            console.setAttachment(Some(&attach));
            config.setSerialPorts(&NSArray::<VZSerialPortConfiguration>::from_slice(&[
                &console,
            ]));
            // No VZ network, filesystem sharing, clipboard, GPU or USB devices.
            config
                .validateWithError()
                .map_err(|e| anyhow::anyhow!("invalid VM configuration: {e}"))?;
            let vm = VZVirtualMachine::initWithConfiguration(VZVirtualMachine::alloc(), &config);
            let (tx, rx) = mpsc::channel();
            let started = RcBlock::new(move |err: *mut NSError| {
                let _ = tx.send(err.as_ref().map(|e| e.to_string()));
            });
            vm.startWithCompletionHandler(&started);
            let deadline = Instant::now() + Duration::from_secs(40);
            if let Some(error) = wait(rx, deadline)? {
                bail!("cannot start isolated VM: {error}")
            }
            let sock = vm
                .socketDevices()
                .firstObject()
                .context("missing vsock")?
                .downcast::<VZVirtioSocketDevice>()
                .map_err(|_| anyhow::anyhow!("bad socket type"))?;
            let connection = loop {
                let (tx, rx) = mpsc::channel();
                let connected = RcBlock::new(
                    move |ptr: *mut VZVirtioSocketConnection, _error: *mut NSError| {
                        let _ = tx.send(Retained::retain(ptr));
                    },
                );
                sock.connectToPort_completionHandler(PORT, &connected);
                if let Some(c) = wait(rx, deadline)? {
                    break c;
                }
                tick();
            };
            let fd = libc::dup(connection.fileDescriptor());
            ensure!(fd >= 0, "vsock descriptor unavailable");
            let stream = File::from_raw_fd(fd);
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(super::bridge(stream));
            });
            let result = wait(
                rx,
                Instant::now() + Duration::from_secs(boot.seconds as u64 + 5),
            )?;
            connection.close();
            let (tx, rx) = mpsc::channel();
            let stopped = RcBlock::new(move |_: *mut NSError| {
                let _ = tx.send(());
            });
            if vm.canStop() {
                vm.stopWithCompletionHandler(&stopped);
                wait(rx, Instant::now() + Duration::from_secs(5))?;
            }
            result
        }
    })
}
