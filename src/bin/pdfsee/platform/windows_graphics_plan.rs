//! Keep the probe lazy: a working DX12 GPU needs no OpenGL driver calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attempt {
    HardwareDx12,
    OpenGl,
    SoftwareDx12,
    AnyDx12,
    ForcedOpenGl,
}

pub(super) fn attempts(
    mode: Option<&str>,
    mut probe: impl FnMut() -> bool,
) -> impl Iterator<Item = Attempt> {
    use Attempt::*;
    let plan: &[Attempt] = match mode {
        Some("glow") => &[ForcedOpenGl],
        Some("dx12") => &[AnyDx12],
        Some("glow-first") => &[OpenGl, AnyDx12],
        _ => &[HardwareDx12, OpenGl, SoftwareDx12],
    };
    plan.iter()
        .copied()
        .filter(move |step| *step != OpenGl || probe())
}

pub(super) fn software_gl(renderer: &str) -> bool {
    let name = renderer.to_ascii_lowercase();
    [
        "gdi generic",
        "llvmpipe",
        "softpipe",
        "swiftshader",
        "software rasterizer",
        "microsoft basic render",
    ]
    .iter()
    .any(|id| name.contains(id))
}

#[cfg(test)]
mod tests {
    use super::{attempts, software_gl, Attempt::*};

    #[test]
    fn dx12_success_never_probes_opengl() {
        assert_eq!(
            attempts(None, || panic!("unexpected probe")).next(),
            Some(HardwareDx12)
        );
    }

    #[test]
    fn probe_controls_fallback_before_software() {
        assert_eq!(
            attempts(Some("auto"), || true).collect::<Vec<_>>(),
            [HardwareDx12, OpenGl, SoftwareDx12]
        );
        assert_eq!(
            attempts(None, || false).collect::<Vec<_>>(),
            [HardwareDx12, SoftwareDx12]
        );
        assert!(software_gl("llvmpipe (LLVM 17)"));
        assert!(software_gl("GDI Generic"));
        assert!(!software_gl("Intel(R) UHD Graphics 620"));
    }

    #[test]
    fn diagnostic_modes_stay_explicit() {
        assert_eq!(
            attempts(Some("glow"), || false).collect::<Vec<_>>(),
            [ForcedOpenGl]
        );
        assert_eq!(
            attempts(Some("dx12"), || true).collect::<Vec<_>>(),
            [AnyDx12]
        );
        assert_eq!(
            attempts(Some("glow-first"), || false).collect::<Vec<_>>(),
            [AnyDx12]
        );
    }
}
