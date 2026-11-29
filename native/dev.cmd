@echo off
rem 개발용 실행: native\dev.cmd   (빌드는 CPU 절반만 씀: .cargo\config.toml)
cd /d "%~dp0"
cargo run -p ssm-gui --bin tabsy %*
