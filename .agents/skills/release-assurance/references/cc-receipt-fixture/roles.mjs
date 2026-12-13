export const tools = {
  cc: ['/usr/bin/cc', '1b99826121ae6682a634e5efe09bd3e3df58ce58e0b28f849114ab5b89139c26'],
  cc1: [
    '/usr/libexec/gcc/x86_64-linux-gnu/13/cc1',
    '5d1679131184e2de4435b426eb264bf13472fe026db8e5c6bc97445814e8e2f4',
  ],
  as: ['/usr/bin/as', '21aff249b692b5c31a44007491f922dcb49f41323e362c57d2ada3f52eddb7f0'],
  ar: ['/usr/bin/ar', '6452af2eea333b8c65e1adb92964fc8f97863ab003fa13f9d12bff5345cd7dbe'],
  collect2: [
    '/usr/libexec/gcc/x86_64-linux-gnu/13/collect2',
    '4d1f341ae5b763b513258ee2812422a45e063c30a2f1924a0cf63d3699f3a158',
  ],
  'ld.lld': [
    '/tc/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld',
    'c30db53247911b065bf8b279bbbcdf8f516702750233a6e6ef815c1826b7ee53',
  ],
};
tools['link-driver'] = tools.cc;
