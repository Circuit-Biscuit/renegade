//! Picture of one of the spike's own native windows (frame, all views, overlays), for S5
//! and S6, where the DevTools screenshot of one page is not enough. Windows only.
//!
//! Uses Windows Graphics Capture on that one window handle: it gets the window's own
//! composited content from the window manager, including Chromium's GPU output, and never
//! anything else on the screen. Tried first and dropped: `PrintWindow` (returns the frame but
//! not Chromium's content, with or without DirectComposition) and copying from the screen (a
//! window that cannot be brought to the front gets whatever covers it). Windows draws a thin
//! yellow border around a window while it is being captured.

use cef::*;
use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Texture2D,
            },
            Dxgi::IDXGIDevice,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::{GA_ROOT, GetAncestor},
    },
    core::{Interface, factory},
};

/// A native window handle as a plain number, so it can cross threads.
pub type Hwnd = usize;

/// The top-level native window of a CEF Views window.
pub fn hwnd_of_window(window: &Window) -> Hwnd {
    window.window_handle().0 as usize
}

/// The top-level native window that holds a browser.
pub fn hwnd_of_browser(browser: &Browser) -> Option<Hwnd> {
    let hwnd = HWND(browser.host()?.window_handle().0.cast());
    // SAFETY: plain query on a window handle owned by this process.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    (!root.0.is_null()).then_some(root.0 as usize)
}

/// Capture the window and save it as PNG. Blocks for up to a second: call it from a thread
/// of its own, not from a CEF thread. Returns the picture's size.
pub fn save(hwnd: Hwnd, path: &std::path::Path) -> Result<(u32, u32), String> {
    let (w, h, bgra) = capture(HWND(hwnd as *mut _)).map_err(|e| e.to_string())?;
    let parent = path.parent().ok_or("no parent directory")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    std::fs::write(path, png(w, h, &bgra)).map_err(|e| e.to_string())?;
    Ok((w, h))
}

fn capture(hwnd: HWND) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    // SAFETY: COM/WinRT calls with interfaces created here; nothing outlives the function.
    unsafe {
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = (device.unwrap(), context.unwrap());
        let winrt_device: IDirect3DDevice =
            CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;

        let item: GraphicsCaptureItem =
            factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(hwnd)?;
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture()?;
        let mut frame = None;
        for _ in 0..100 {
            if let Ok(next) = pool.TryGetNextFrame() {
                frame = Some(next);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let frame = frame.ok_or_else(|| {
            windows::core::Error::new(windows::core::HRESULT(-1), "no frame within a second")
        })?;
        let texture: ID3D11Texture2D = frame
            .Surface()?
            .cast::<IDirect3DDxgiInterfaceAccess>()?
            .GetInterface()?;

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;
        let mut staging = None;
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.unwrap();
        context.CopyResource(&staging, &texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let (w, h) = (desc.Width, desc.Height);
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h as usize {
            let start = (mapped.pData as *const u8).add(row * mapped.RowPitch as usize);
            bgra.extend_from_slice(std::slice::from_raw_parts(start, w as usize * 4));
        }
        context.Unmap(&staging, 0);
        let _ = session.Close();
        let _ = pool.Close();
        Ok((w, h, bgra))
    }
}

/// Minimal PNG writer: 8-bit RGB, stored (uncompressed) deflate blocks.
fn png(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w * h * 3 + h) as usize);
    for row in bgra.chunks(w as usize * 4) {
        raw.push(0);
        row.chunks(4).for_each(|p| raw.extend([p[2], p[1], p[0]]));
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(0xffff).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(blocks.peek().is_none() as u8);
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        out.extend(crc32(&out[start..]).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend(w.to_be_bytes());
    header.extend(h.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &zlib);
    chunk(b"IEND", &[]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
