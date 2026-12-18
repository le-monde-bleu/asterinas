// SPDX-License-Identifier: MPL-2.0

use super::descriptor::Files;

pub(super) fn prepare(files: &Files) -> Result<(), isize> {
    static BODY: [u8; 32768] = [b'N'; 32768];
    files.install_asset("/volume/nginx.conf", include_bytes!("../nginx.conf"))?;
    files.install_asset("/volume/index.html", &BODY)
}
