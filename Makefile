.PHONY: help build clean test rsync rc webserver apiserver rsagent-package rsagent-package-linux-amd64 rsagent-package-linux-arm64 release release-linux-x86_64 release-linux-aarch64 release-darwin-x86_64 release-darwin-aarch64 docker-build docker-push

# Default target
help:
	@echo "Available targets:"
	@echo "  build                 - Build all binaries (rsync, rc, apiserver)"
	@echo "  rsync                 - Build only rsync binary"
	@echo "  rc                    - Build only rc binary"
	@echo "  apiserver             - Build only apiserver binary"
	@echo "  docker-build          - Build Docker image (xy:latest)"
	@echo "  docker-push           - Build and push Docker image"
	@echo "  dev-deploy            - Build + push ghcr.io + deploy to xy"
	@echo "  dev-deploy-local      - Build + direct import K3s + deploy (fastest)"
	@echo "  dev-deploy-build-only - Only build dev image (no deploy)"
	@echo "  dev-deploy-rollback   - Rollback xy to previous release"
	@echo "  rsagent-package       - Build rsagent binary and package it as tar.gz"
	@echo "  rsagent-package-linux-amd64 - Cross-compile rsagent for linux/amd64 and package"
	@echo "  rsagent-package-linux-arm64 - Cross-compile rsagent for linux/arm64 and package"
	@echo "  release               - Build release binaries for all platforms"
	@echo "  release-linux-x86_64  - Build release binaries for Linux x86_64"
	@echo "  release-linux-aarch64 - Build release binaries for Linux aarch64"
	@echo "  release-darwin-x86_64 - Build release binaries for Darwin x86_64"
	@echo "  release-darwin-aarch64 - Build release binaries for Darwin aarch64"
	@echo "  clean                 - Clean build artifacts"
	@echo "  test                  - Run tests for all projects"

# Build all binaries
build: rsync rc apiserver

# Build rsync binary
rsync:
	@echo "Building rsync..."
	cargo build --release -p rsync
	mkdir -p bin
	cp target/release/rsync bin/

# Build rc binary
rc:
	@echo "Building rc..."
	cargo build --release -p rc
	mkdir -p bin
	cp target/release/rc bin/

# Build apiserver binary
apiserver:
	@echo "Building apiserver..."
	cargo build --release -p apiserver
	mkdir -p bin
	cp target/release/apiserver bin/

# Build release binaries for all platforms
release: release-linux-x86_64 release-linux-aarch64 release-darwin-x86_64 release-darwin-aarch64

# Build release binaries for Linux x86_64
release-linux-x86_64:
	@echo "Building release binaries for Linux x86_64..."
	CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc \
		cargo build --release --target x86_64-unknown-linux-gnu -p rsync -p rc -p apiserver
	mkdir -p bin
	cp target/x86_64-unknown-linux-gnu/release/rsync bin/rsync-linux-x86_64
	cp target/x86_64-unknown-linux-gnu/release/rc bin/rc-linux-x86_64
	cp target/x86_64-unknown-linux-gnu/release/apiserver bin/apiserver-linux-x86_64

# Build release binaries for Linux aarch64
release-linux-aarch64:
	@echo "Building release binaries for Linux aarch64..."
	CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
		cargo build --release --target aarch64-unknown-linux-gnu -p rsync -p rc -p apiserver
	mkdir -p bin
	cp target/aarch64-unknown-linux-gnu/release/rsync bin/rsync-linux-aarch64
	cp target/aarch64-unknown-linux-gnu/release/rc bin/rc-linux-aarch64
	cp target/aarch64-unknown-linux-gnu/release/apiserver bin/apiserver-linux-aarch64

# Build release binaries for Darwin x86_64
release-darwin-x86_64:
	@echo "Building release binaries for Darwin x86_64..."
	cargo build --release --target x86_64-apple-darwin -p rsync -p rc -p apiserver
	mkdir -p bin
	cp target/x86_64-apple-darwin/release/rsync bin/rsync-darwin-x86_64
	cp target/x86_64-apple-darwin/release/rc bin/rc-darwin-x86_64
	cp target/x86_64-apple-darwin/release/apiserver bin/apiserver-darwin-x86_64

# Build release binaries for Darwin aarch64
release-darwin-aarch64:
	@echo "Building release binaries for Darwin aarch64..."
	cargo build --release --target aarch64-apple-darwin -p rsync -p rc -p apiserver
	mkdir -p bin
	cp target/aarch64-apple-darwin/release/rsync bin/rsync-darwin-aarch64
	cp target/aarch64-apple-darwin/release/rc bin/rc-darwin-aarch64
	cp target/aarch64-apple-darwin/release/apiserver bin/apiserver-darwin-aarch64

# Clean build artifacts
clean:
	cargo clean
	rm -rf bin/

# Run tests for all projects
test:
	cargo test --workspace

# Quick test to verify binaries
test-binaries:
	@echo "Testing rsync binary..."
	bin/rsync --help || echo "rsync binary not found or failed"
	@echo "Testing rc binary..."
	bin/rc --help || echo "rc binary not found or failed"
	@echo "Testing apiserver binary..."
	bin/apiserver --help || echo "apiserver binary not found or failed"

.PHONY: fmt-check
fmt-check:
	cargo fmt -- --check

.PHONY: fmt
fmt:
	cargo fmt

.PHONY: clippy
clippy:
	cargo clippy 

.PHONY: run-apiserver
run-apiserver:
	cd webserver && make build
	cd ..
	API_CONFIG="manifest/dev/remote_ocr.toml" cargo run -p apiserver

# Docker targets
.PHONY: docker-build
docker-build:
	@echo "Building Docker image xy:latest..."
	docker build -t xy:latest -f Dockerfile .

.PHONY: docker-push
docker-push: docker-build
	@echo "Pushing Docker image..."
	@read -p "Enter image registry (e.g., ghcr.io/abrance/rsde/xy): " REGISTRY; \
	docker tag xy:latest $$REGISTRY:latest; \
	docker push $$REGISTRY:latest

# Dev deploy targets (本地测试部署到 xy 环境)
.PHONY: dev-deploy dev-deploy-local dev-deploy-build-only dev-deploy-rollback
dev-deploy:
	@bash scripts/dev-deploy.sh

dev-deploy-local:
	@bash scripts/dev-deploy.sh --local

dev-deploy-build-only:
	@bash scripts/dev-deploy.sh --build-only

dev-deploy-rollback:
	@bash scripts/dev-deploy.sh --rollback

# ============================================================================
# rsagent 安装包构建
# ============================================================================
.PHONY: rsagent-package
rsagent-package:
	@echo "Building rsagent package..."
	@bash scripts/build-rsagent-package.sh

.PHONY: rsagent-package-linux-amd64
rsagent-package-linux-amd64:
	@echo "Building rsagent package for Linux amd64..."
	@CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc \
		cargo build --release --target x86_64-unknown-linux-gnu -p rsagent
	@bash scripts/build-rsagent-package.sh \
		--os linux --arch amd64 --skip-build

.PHONY: rsagent-package-linux-arm64
rsagent-package-linux-arm64:
	@echo "Building rsagent package for Linux arm64..."
	@CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
		cargo build --release --target aarch64-unknown-linux-gnu -p rsagent
	@bash scripts/build-rsagent-package.sh \
		--os linux --arch arm64 --skip-build