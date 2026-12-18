//! The only code that calls Vulkan, behind [`Driver`]'s safe questions. Each `unsafe` block says
//! which of Vulkan's valid-usage rules the call meets; the rules hold for any answer a driver
//! gives, so nothing a driver returns can make a later call invalid. Counts a driver returns are
//! bounded by [`Limits`] before anything is allocated for them.
//!
//! The capability questions create no logical device and do no work on a GPU; [`encoder`] does
//! both, to encode video.

mod codec;
pub(crate) mod compute;
pub(crate) mod decoder;
pub(crate) mod encoder;
mod video;

use std::ffi::{CStr, c_void};
use std::ptr;

use ash::vk;
use pieria_core::Limits;

use crate::driver::{DeviceAnswer, DriverAnswer, Failure};
use crate::names;

const VIDEO_QUEUE: &str = "VK_KHR_video_queue";
const DRIVER_PROPERTIES: &str = "VK_KHR_driver_properties";
const PCI_BUS_INFO: &str = "VK_EXT_pci_bus_info";

/// The most devices Pieria describes. Every device costs a few hundred queries, so the cap
/// keeps a driver that lists millions from making the command run for hours.
pub(crate) const MAX_DEVICES: u32 = 64;
/// The most extensions Pieria reads per device; drivers list a few hundred. With
/// [`MAX_DEVICES`] it bounds all the extensions read to about 17 MB.
const MAX_EXTENSIONS: u32 = 1024;
/// The most queue families Pieria reads per device; drivers list a handful.
const MAX_QUEUE_FAMILIES: u32 = 256;
/// The most format entries Pieria reads per query; drivers list a few.
const MAX_FORMATS: u32 = 256;

/// What opening Vulkan came to.
pub(crate) enum Opened {
    /// The loader answered; the devices are listed.
    Ready(Box<Vulkan>),
    /// No Vulkan library could be loaded.
    NoLibrary,
    /// The loader offers only Vulkan 1.0.
    LoaderTooOld,
    /// The loader (of this version, if it said) couldn't create an instance: this result.
    NoDriver(Option<u32>, i32),
    /// Listing the devices failed (the loader's version is given).
    Failed(u32, Failure),
}

/// An open Vulkan instance and the devices it lists.
pub(crate) struct Vulkan {
    loader_version: u32,
    devices: Vec<PhysicalDevice>,
    devices_cut: bool,
    video: Option<ash::khr::video_queue::Instance>,
    instance: ash::Instance,
    // Keeps the loader library loaded while `instance` is used; dropped after it.
    _entry: ash::Entry,
    limits: Limits,
}

struct PhysicalDevice {
    handle: vk::PhysicalDevice,
    properties: vk::PhysicalDeviceProperties,
    extensions: Vec<String>,
    /// What went wrong listing its extensions.
    problems: Vec<String>,
}

/// Loads the system's Vulkan library, creates an instance and lists its devices.
pub(crate) fn open(limits: &Limits) -> Opened {
    // SAFETY: loading the Vulkan loader runs its initialisers, as in any Vulkan program. ash
    // loads it only by its standard file names and checks it exports vkGetInstanceProcAddr,
    // from which every other function is looked up.
    let Ok(entry) = (unsafe { ash::Entry::load() }) else {
        return Opened::NoLibrary;
    };
    // SAFETY: vkEnumerateInstanceVersion is a global command; its only parameter is the
    // out-pointer ash passes, and ash treats a loader without it as Vulkan 1.0.
    let version = match unsafe { entry.try_enumerate_instance_version() } {
        Ok(Some(version)) if version >= vk::API_VERSION_1_1 => version,
        Ok(_) => return Opened::LoaderTooOld,
        Err(e) => return Opened::NoDriver(None, e.as_raw()),
    };
    let app = vk::ApplicationInfo::default()
        .engine_name(c"Pieria")
        .api_version(vk::API_VERSION_1_3);
    let info = vk::InstanceCreateInfo::default().application_info(&app);
    // SAFETY: `info` is a valid VkInstanceCreateInfo: its sType is set, it enables no layers or
    // extensions, and its application info names Vulkan 1.3: at least 1.0, as required, and a
    // 1.1 or later loader accepts any version. No allocator is passed.
    let instance = match unsafe { entry.create_instance(&info, None) } {
        Ok(instance) => instance,
        Err(e) => return Opened::NoDriver(Some(version), e.as_raw()),
    };
    let video = video::functions(&entry, &instance);
    let mut vulkan = Vulkan {
        loader_version: version,
        devices: Vec::new(),
        devices_cut: false,
        video,
        instance,
        _entry: entry,
        limits: *limits,
    };
    match vulkan.list_devices() {
        Ok(Listed { items, cut }) => {
            vulkan.devices = items;
            vulkan.devices_cut = cut;
            Opened::Ready(Box::new(vulkan))
        }
        Err(e) => Opened::Failed(version, e),
    }
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        // SAFETY: nothing was created from the instance (physical devices aren't created or
        // destroyed), so no child object outlives it, as vkDestroyInstance requires, and it
        // isn't used again. No allocator was passed at creation.
        unsafe { self.instance.destroy_instance(None) };
    }
}

impl Vulkan {
    /// The loader's Vulkan version.
    pub(crate) fn loader_version(&self) -> u32 {
        self.loader_version
    }

    /// Whether the loader listed more than [`MAX_DEVICES`] devices.
    pub(crate) fn devices_cut(&self) -> bool {
        self.devices_cut
    }

    fn list_devices(&self) -> Result<Listed<PhysicalDevice>, Failure> {
        let enumerate = self.instance.fp_v1_0().enumerate_physical_devices;
        let handle = self.instance.handle();
        let handles = two_calls(
            &self.limits,
            MAX_DEVICES,
            vk::PhysicalDevice::null(),
            |count, out| {
                // SAFETY: a valid instance; `count` points to a u32, and `out` is null or points
                // to `*count` elements (VUID-vkEnumeratePhysicalDevices-pPhysicalDevices-parameter).
                unsafe { enumerate(handle, count, out) }
            },
        )?;
        let items = handles
            .items
            .into_iter()
            .map(|handle| {
                // SAFETY: `handle` was just listed by this instance.
                let properties = unsafe { self.instance.get_physical_device_properties(handle) };
                let (extensions, problems) = extension_names(self.extensions_of(handle));
                PhysicalDevice {
                    handle,
                    properties,
                    extensions,
                    problems,
                }
            })
            .collect();
        Ok(Listed {
            items,
            cut: handles.cut,
        })
    }

    fn extensions_of(
        &self,
        device: vk::PhysicalDevice,
    ) -> Result<Listed<vk::ExtensionProperties>, Failure> {
        let enumerate = self
            .instance
            .fp_v1_0()
            .enumerate_device_extension_properties;
        let blank = vk::ExtensionProperties::default();
        two_calls(&self.limits, MAX_EXTENSIONS, blank, |count, out| {
            // SAFETY: a device of this instance; no layer name (null); `count` points to a u32
            // and `out` is null or points to `*count` elements.
            unsafe { enumerate(device, ptr::null(), count, out) }
        })
    }

    fn device(&self, index: usize) -> Option<&PhysicalDevice> {
        self.devices.get(index)
    }

    /// Each device's name and PCI vendor ID, in the loader's order.
    pub(crate) fn names(&self) -> Vec<(String, u32)> {
        let named = |d: &PhysicalDevice| {
            let p = &d.properties;
            (names::text(&p.device_name), p.vendor_id)
        };
        self.devices.iter().map(named).collect()
    }
}

impl PhysicalDevice {
    fn has(&self, extension: &str) -> bool {
        self.extensions.iter().any(|e| e == extension)
    }

    /// Whether Vulkan 1.1's physical-device queries may be used on it: the instance is 1.1 or
    /// later, and so must the device be.
    fn is_1_1(&self) -> bool {
        self.properties.api_version >= vk::API_VERSION_1_1
    }

    fn answer(&self, instance: &ash::Instance) -> DeviceAnswer {
        let p = &self.properties;
        let mut answer = DeviceAnswer {
            name: names::text(&p.device_name),
            vendor_id: p.vendor_id,
            device_id: p.device_id,
            kind: p.device_type.as_raw(),
            api_version: p.api_version,
            driver_version: p.driver_version,
            driver: None,
            pci: None,
        };
        if !self.is_1_1() {
            return answer;
        }
        let want_driver = p.api_version >= vk::API_VERSION_1_2 || self.has(DRIVER_PROPERTIES);
        let want_pci = self.has(PCI_BUS_INFO);
        let mut driver = vk::PhysicalDeviceDriverProperties::default();
        let mut pci = vk::PhysicalDevicePCIBusInfoPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default();
        if want_driver {
            driver.p_next = properties.p_next;
            properties.p_next = ptr::from_mut(&mut driver).cast::<c_void>();
        }
        if want_pci {
            pci.p_next = properties.p_next;
            properties.p_next = ptr::from_mut(&mut pci).cast::<c_void>();
        }
        // SAFETY: the device is Vulkan 1.1 or later, so vkGetPhysicalDeviceProperties2 may be
        // used on it. Each chained structure has its sType set and is defined by core Vulkan 1.2
        // or an extension the device lists (VUID-VkPhysicalDeviceProperties2-pNext-pNext), and
        // all of them live until the call returns.
        unsafe { instance.get_physical_device_properties2(self.handle, &mut properties) };
        if want_driver {
            answer.driver = Some(DriverAnswer {
                id: driver.driver_id.as_raw(),
                name: names::text(&driver.driver_name),
                info: names::text(&driver.driver_info),
            });
        }
        if want_pci {
            answer.pci = Some([
                pci.pci_domain,
                pci.pci_bus,
                pci.pci_device,
                pci.pci_function,
            ]);
        }
        answer
    }
}

/// The items of a list a driver gave, and whether it had more than Pieria read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Listed<T> {
    pub(crate) items: Vec<T>,
    pub(crate) cut: bool,
}

/// A device's extension names, and the problems to report for it: a failed listing leaves it
/// with none, so nothing more is asked about its video, and the rest of the report stands.
fn extension_names(
    listed: Result<Listed<vk::ExtensionProperties>, Failure>,
) -> (Vec<String>, Vec<String>) {
    match listed {
        Ok(Listed { items, cut }) => {
            let names = items
                .iter()
                .map(|e| names::text(&e.extension_name))
                .collect();
            let problems = if cut {
                vec![format!(
                    "more than {MAX_EXTENSIONS} extensions; the rest were left out"
                )]
            } else {
                Vec::new()
            };
            (names, problems)
        }
        Err(e) => (Vec::new(), vec![format!("listing extensions: {e}")]),
    }
}

/// Vulkan's two-call idiom: asks how many items there are, allocates room for at most `most`
/// of them within `limits`, and asks again for the items. `call` gets a count and a buffer
/// pointer that is either null or points to that many elements; it returns the call's result.
/// A list longer than the room, whether from the start or grown between the calls, comes back
/// as its first items, marked cut (the driver answers `VK_INCOMPLETE`).
fn two_calls<T: Clone>(
    limits: &Limits,
    most: u32,
    blank: T,
    mut call: impl FnMut(&mut u32, *mut T) -> vk::Result,
) -> Result<Listed<T>, Failure> {
    let mut count = 0;
    check(call(&mut count, ptr::null_mut()))?;
    let room = bounded::<T>(count.min(most), limits)?;
    let mut items = vec![blank; room];
    let mut written = u32::try_from(items.len()).unwrap_or(0);
    let result = call(&mut written, items.as_mut_ptr());
    check(result)?;
    items.truncate(usize::try_from(written).unwrap_or(0));
    Ok(Listed {
        items,
        cut: count > most || result == vk::Result::INCOMPLETE,
    })
}

/// `count` items of `T` as a length to allocate, within `limits`.
fn bounded<T>(count: u32, limits: &Limits) -> Result<usize, Failure> {
    let count = limits.elements(u64::from(count), 0)?;
    let bytes = (count as u64).saturating_mul(size_of::<T>() as u64);
    limits.allocation(bytes, 0)?;
    Ok(count)
}

fn check(result: vk::Result) -> Result<(), Failure> {
    match result {
        vk::Result::SUCCESS | vk::Result::INCOMPLETE => Ok(()),
        e => Err(Failure::Vulkan(e.as_raw())),
    }
}

/// Whether the loader found the named instance-level function.
fn has_function(entry: &ash::Entry, instance: &ash::Instance, name: &CStr) -> bool {
    // SAFETY: a valid instance and a NUL-terminated name (vkGetInstanceProcAddr's rules).
    unsafe { entry.get_instance_proc_addr(instance.handle(), name.as_ptr()) }.is_some()
}

/// Runs `test` on the one thread every Vulkan test of this crate shares, returning once it has
/// and failing as it fails. NVIDIA's driver (580) can deadlock when one thread destroys a device
/// while another thread that used Vulkan exits, as each test's own thread does when tests run
/// in parallel; a thread that lives as long as the test process never exits under another test.
#[cfg(test)]
pub(crate) fn on_gpu_thread(test: impl FnOnce() + Send + 'static) {
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Mutex, OnceLock, PoisonError};
    type Job = Box<dyn FnOnce() + Send>;
    static THREAD: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let jobs = THREAD.get_or_init(|| {
        let (send, receive) = channel::<Job>();
        std::thread::Builder::new()
            .name("gpu-tests".to_owned())
            .spawn(move || receive.into_iter().for_each(|job| job()))
            .expect("a thread for the GPU tests");
        Mutex::new(send)
    });
    let (done, result) = channel();
    let job: Job = Box::new(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(test));
        // The test waits for this answer, so it can't have gone.
        let _ = done.send(outcome);
    });
    jobs.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .send(job)
        .expect("the GPU test thread is running");
    if let Err(payload) = result.recv().expect("the GPU test thread answers") {
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("the test panicked on the GPU test thread");
        panic!("{message}");
    }
}

/// The one Vulkan instance the GPU tests share, opened the first time it's asked for on the
/// thread asking (the GPU test thread, [`on_gpu_thread`]) and kept for the life of the process.
/// NVIDIA's driver lists its GPU only in a process's first 18 instances, so tests that each
/// opened their own could, run together, find no NVIDIA device after the eighteenth.
#[cfg(test)]
pub(crate) fn shared_gpu() -> &'static crate::Gpu {
    thread_local! {
        static GPU: &'static crate::Gpu = Box::leak(Box::new(
            crate::Gpu::open(&Limits::default()).expect("a Vulkan instance for the GPU tests"),
        ));
    }
    GPU.with(|gpu| *gpu)
}

#[cfg(test)]
mod tests;
