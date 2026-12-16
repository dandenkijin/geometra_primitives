# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

### Added
- x86_64 Backend: Cranelift AVX2 SIMD Codegen implementation
- Proper ELF text section extraction in execute_code function
- Updated Cargo.toml and Cargo.lock for Cranelift dependencies

### Changed
- Modified src/ir/backend/x86_64/mod.rs to use text_section extraction instead of full code array
- Updated allocation logic to use text_section.len() instead of code.len()
- Modified copy operation to use text_section.as_ptr() instead of code.as_ptr()

### Fixed
- Fixed alignment calculation to use text_section length instead of code length
- Ensured proper memory allocation size based on actual text section size

## [2026-12-02] - 2026-12-02

### Added
- Initial Cranelift AVX2 SIMD codegen implementation for x86_64 backend
- ELF text section extraction functionality
- Updated Cargo dependencies for Cranelift

### Changed
- Refactored execute_code function to use extracted text section
- Updated allocation and copy operations to work with text section
- Improved memory allocation precision

## [2026-11-30] - 2026-11-30

### Added
- Initial scaffold implementation for x86_64 backend using Cranelift
- Basic module setup with Cranelift imports and configuration
- Preliminary AVX2 support configuration

### Changed
- Initial project structure for x86_64 backend development

## [2026-11-28] - 2026-11-28

### Added
- Core IR layer implementation with atomic multivector tokens
- DAG topology and metric pruning
- Dual lowering implementation

## [2026-09-30] - 2026-09-30

### Added
- Initial IR parsing and identifier resolution
- Symbol table integration
- Grade-based IR lowering