//! PDF report generator via HTML-to-PDF conversion
//!
//! Generates PDF reports by first creating an HTML report and then converting
//! it to PDF using headless Chrome/Chromium or another specified converter.
//!
//! This approach provides:
//! - High-quality PDFs with proper graph rendering
//! - Same visualization as HTML reports (Mermaid diagrams)
//! - No dependency on complex PDF generation libraries

use super::html::HtmlReporter;
use crate::core::report::{ReportContext, ReportGenerator};
use std::error::Error;
use std::path::Path;
use std::process::Command;

/// PDF report generator using HTML-to-PDF conversion
pub struct PdfReporter {
    /// Optional custom PDF converter command
    converter: Option<String>,
}

impl PdfReporter {
    /// Create a new PDF reporter
    #[must_use]
    pub const fn new() -> Self {
        Self { converter: None }
    }

    /// Create a PDF reporter with a custom converter
    #[must_use]
    #[allow(clippy::missing_const_for_fn)]
    pub fn with_converter(converter: &str) -> Self {
        Self {
            converter: Some(converter.to_owned()),
        }
    }

    /// Detect available Chrome/Chromium browser
    fn detect_chrome() -> Option<String> {
        // Try common Chrome/Chromium executables in order of preference
        let candidates = [
            "google-chrome",
            "chrome",
            "chromium",
            "chromium-browser",
            "google-chrome-stable",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", // macOS
            "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",   // Windows
            "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
        ];

        for candidate in candidates {
            if let Ok(output) = Command::new(candidate).arg("--version").output() {
                if output.status.success() {
                    return Some(candidate.to_owned());
                }
            }
        }

        None
    }

    /// Generate PDF from HTML file using Chrome/Chromium
    fn html_to_pdf_chrome(
        chrome_cmd: &str,
        html_path: &Path,
        pdf_path: &Path,
    ) -> Result<(), Box<dyn Error>> {
        // Suppress DBus warnings by redirecting stderr to /dev/null
        use std::process::Stdio;

        let status = Command::new(chrome_cmd)
            .arg("--headless=new")
            .arg("--disable-gpu")
            // Force complete rendering and JavaScript execution
            .arg("--run-all-compositor-stages-before-draw")
            // Extended timeout to ensure all JavaScript (including setTimeout) has time to complete
            .arg("--virtual-time-budget=60000") // 60 seconds for JS and timeouts to complete
            .arg("--enable-features=NetworkService,NetworkServiceInProcess")
            // Force synchronous painting and wait for layout
            .arg("--enable-automation")
            // Ensure lazy loading doesn't interfere
            .arg("--disable-lazy-loading")
            .arg(format!("--print-to-pdf={}", pdf_path.display()))
            .arg(format!("file://{}", html_path.canonicalize()?.display()))
            .stderr(Stdio::null())
            .stdout(Stdio::null())
            .status()?;

        if !status.success() {
            return Err(format!(
                "Chrome PDF conversion failed ({status}). If you are running as root, use an \
                 ordinary account: Chrome refuses to start as root."
            )
            .into());
        }

        Ok(())
    }

    /// Convert HTML report to PDF
    fn convert_html_to_pdf(&self, html_path: &Path, pdf_path: &Path) -> Result<(), Box<dyn Error>> {
        // Use custom converter if provided
        if let Some(converter) = &self.converter {
            return Self::html_to_pdf_chrome(converter, html_path, pdf_path);
        }

        // Try to auto-detect Chrome/Chromium
        if let Some(chrome) = Self::detect_chrome() {
            return Self::html_to_pdf_chrome(&chrome, html_path, pdf_path);
        }

        // No converter available
        Err("PDF conversion failed: Chrome/Chromium not found.\n\
            \n\
            To generate PDF reports, install Chrome or Chromium:\n\
            \n\
            • Ubuntu/Debian:  sudo apt install chromium-browser\n\
            • Fedora/RHEL:    sudo dnf install chromium\n\
            • macOS:          brew install --cask google-chrome\n\
            • Windows:        Download from https://www.google.com/chrome/\n\
            \n\
            Alternatively, specify a custom PDF converter:\n\
              --pdf-converter /path/to/chrome\n\
            "
        .into())
    }
}

impl Default for PdfReporter {
    fn default() -> Self {
        Self::new()
    }
}

impl ReportGenerator for PdfReporter {
    /// Generate PDF report via HTML-to-PDF conversion
    ///
    /// First generates an HTML report, then converts it to PDF using
    /// headless Chrome/Chromium or a specified converter.
    fn generate(&self, ctx: &ReportContext, output_path: &Path) -> Result<(), Box<dyn Error>> {
        // A new file only this account can read, under a random name. In a shared temporary
        // directory a name that can be guessed can be put there first, as a link to a file
        // of ours or with another page in it. Dropping it deletes it, on failure too.
        let html = tempfile::Builder::new()
            .prefix("nuanalytics-report-")
            .suffix(".html")
            .tempfile()?;

        HtmlReporter::new().generate(ctx, html.path())?;
        self.convert_html_to_pdf(html.path(), output_path)
    }

    /// Render method for consistency with other reporters
    fn render(&self, _ctx: &ReportContext) -> Result<String, Box<dyn Error>> {
        Ok(String::from(
            "PDF reports are generated via HTML-to-PDF conversion.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::metrics_export::CurriculumSummary;
    use crate::core::models::{Plan, School, DAG};
    use crate::core::report::term_scheduler::TermPlan;
    use std::collections::HashMap;

    /// A converter that records what it was given instead of printing: its arguments in
    /// `<pdf>.args`, the page as the PDF, and `ls -l` of the page.
    #[cfg(unix)]
    fn recording_converter(dir: &Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("chrome.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\n\
             for arg; do\n  case $arg in\n    --print-to-pdf=*) pdf=${arg#*=};;\n    \
             file://*) page=${arg#file://};;\n  esac\ndone\n\
             printf '%s\\n' \"$@\" > \"$pdf.args\"\n\
             cp \"$page\" \"$pdf\"\nls -l \"$page\" > \"$pdf.mode\"\n",
        )
        .expect("write");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        script
    }

    /// The page is printed from a private file with a name nobody can predict, which is gone
    /// afterwards, by a browser with its sandbox and site isolation on.
    #[cfg(unix)]
    #[test]
    fn test_the_page_is_private_and_the_browser_keeps_its_protections() {
        let dir = tempfile::tempdir().expect("tempdir");
        let school = School::new("Test University".to_string());
        let plan = Plan::new("CS Plan".to_string(), "BS".to_string());
        let metrics = HashMap::new();
        let summary = CurriculumSummary::from_metrics(&plan, &school, &metrics);
        let dag = DAG::new();
        let term_plan = TermPlan::new(8, false, 15.0);
        let ctx = ReportContext::new(&school, &plan, None, &metrics, &summary, &dag, &term_plan);

        let converter = recording_converter(dir.path());
        let reporter = PdfReporter::with_converter(&converter.to_string_lossy());
        let mut pages = Vec::new();
        for name in ["a.pdf", "b.pdf"] {
            let pdf = dir.path().join(name);
            reporter.generate(&ctx, &pdf).expect("a PDF");
            let read = |suffix: &str| {
                std::fs::read_to_string(dir.path().join(format!("{name}{suffix}"))).expect(name)
            };
            assert!(read("").contains("Test University"));
            assert!(read(".mode").starts_with("-rw-------"), "{}", read(".mode"));
            let args = read(".args");
            for flag in ["no-sandbox", "IsolateOrigins", "site-per-process"] {
                assert!(!args.contains(flag), "{flag}: {args}");
            }
            let page = args.lines().find_map(|a| a.strip_prefix("file://"));
            let page = page.expect("a page").to_string();
            assert!(!Path::new(&page).exists(), "{page} was left behind");
            pages.push(page);
        }
        assert_ne!(pages[0], pages[1]);
    }
}
