//! The D3D11 device shared by capture, GPU conversion and the hardware encoder.

use std::os::raw::c_void;

use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
};
use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_DESC, IDXGIDevice};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::core::Interface;

use crate::{CaptureError, Result};

/// A D3D11 device with multithread protection enabled (capture callbacks and the encoder thread
/// both submit work to it).
#[derive(Clone)]
pub struct D3dDevice {
    pub(crate) device: ID3D11Device,
    pub(crate) context: ID3D11DeviceContext,
    pub(crate) winrt: IDirect3DDevice,
    has_video: bool,
}

// SAFETY: D3D11 devices are free-threaded; the immediate context is protected by
// `SetMultithreadProtected(true)` below. The WinRT wrapper is agile.
unsafe impl Send for D3dDevice {}
// SAFETY: see above.
unsafe impl Sync for D3dDevice {}

impl D3dDevice {
    /// Create a device on the default graphics card. Without a usable one: a device without video
    /// functions, if necessary the one Windows emulates on the processor (WARP).
    pub fn new() -> Result<Self> {
        let bgra = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        // For testing; must match `luhave_media::NO_GPU_ENV`.
        if std::env::var_os("LUHAVE_NO_GPU").is_some() {
            return Self::create(D3D_DRIVER_TYPE_WARP, bgra, false);
        }
        let video = bgra | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        Self::create(D3D_DRIVER_TYPE_HARDWARE, video, true).or_else(|first| {
            tracing::warn!(error = %first, "no graphics card with video functions; converting on the processor");
            Self::create(D3D_DRIVER_TYPE_HARDWARE, bgra, false)
                .or_else(|_| Self::create(D3D_DRIVER_TYPE_WARP, bgra, false))
                .map_err(|_| first)
        })
    }

    fn create(
        driver: D3D_DRIVER_TYPE,
        flags: D3D11_CREATE_DEVICE_FLAG,
        has_video: bool,
    ) -> Result<Self> {
        let mut device = None;
        let mut context = None;
        // SAFETY: out-pointers are valid locals; feature level slice outlives the call.
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(CaptureError::win("creating the Direct3D 11 device"))?;
        let device: ID3D11Device =
            device.ok_or_else(|| CaptureError::Unsupported("no D3D11 device returned".into()))?;
        let context: ID3D11DeviceContext =
            context.ok_or_else(|| CaptureError::Unsupported("no D3D11 context returned".into()))?;

        let mt: ID3D11Multithread = context
            .cast()
            .map_err(CaptureError::win("enabling D3D11 multithreading"))?;
        // SAFETY: simple setter on a valid interface.
        let _ = unsafe { mt.SetMultithreadProtected(true) };

        let dxgi: IDXGIDevice = device
            .cast()
            .map_err(CaptureError::win("querying the DXGI device"))?;
        // SAFETY: dxgi is a valid DXGI device.
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .map_err(CaptureError::win("creating the WinRT Direct3D device"))?;
        let winrt: IDirect3DDevice = inspectable
            .cast()
            .map_err(CaptureError::win("casting the WinRT Direct3D device"))?;

        Ok(Self {
            device,
            context,
            winrt,
            has_video,
        })
    }

    /// Whether [`super::Converter`] can work on this device. If not, pictures have to be read back
    /// ([`super::Readback`]) and converted on the processor.
    pub fn has_video(&self) -> bool {
        self.has_video
    }

    /// The WinRT wrapper. (Accessed through a method so closures capture the whole
    /// `D3dDevice`, which is `Send + Sync`, rather than the bare field, which is not.)
    pub(crate) fn winrt(&self) -> &IDirect3DDevice {
        &self.winrt
    }

    fn adapter_desc(&self) -> windows::core::Result<DXGI_ADAPTER_DESC> {
        let dxgi: IDXGIDevice = self.device.cast()?;
        // SAFETY: valid interfaces; GetDesc fills a plain struct.
        unsafe { dxgi.GetAdapter()?.GetDesc() }
    }

    /// Name of the GPU this device runs on (for logs and the UI).
    pub fn adapter_name(&self) -> String {
        match self.adapter_desc() {
            Ok(desc) => {
                let len = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                String::from_utf16_lossy(&desc.Description[..len])
            }
            Err(_) => "unknown GPU".into(),
        }
    }

    /// PCI vendor id of the GPU (0 if unknown).
    pub fn vendor_id(&self) -> u32 {
        self.adapter_desc().map(|d| d.VendorId).unwrap_or(0)
    }

    /// A new owning reference to the raw `ID3D11Device*` (reference count +1). The
    /// receiver (FFmpeg's D3D11 device context) becomes responsible for releasing it.
    pub fn new_raw_device_ref(&self) -> *mut c_void {
        self.device.clone().into_raw()
    }
}
