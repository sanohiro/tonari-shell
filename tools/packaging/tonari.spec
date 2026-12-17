# Preserve the tested static PIE byte for byte, including its build ID.
%global _binary_payload w9.zstdio
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
Name: tonari
Version: %{tonari_version}
Release: 1
Summary: Bash-compatible shell with interactive history and completion
License: MIT
URL: https://github.com/sanohiro/tonari-shell

%description
Tonari runs Bash syntax and provides inline suggestions and searchable history.

%install
cp -a "%{_sourcedir}/usr" "%{buildroot}/"

%files
%defattr(-,root,root,-)
/usr/bin/tonari
/usr/libexec/tonari
/usr/share/doc/tonari
