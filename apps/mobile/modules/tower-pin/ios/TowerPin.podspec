Pod::Spec.new do |s|
  s.name           = 'TowerPin'
  s.version        = '1.0.0'
  s.summary        = 'Out-of-band SHA-256 certificate pinning for Winktower LAN HTTPS'
  s.homepage       = 'https://github.com/saadel/winktower'
  s.license        = 'MIT'
  s.author         = 'Winktower'
  s.platforms      = { :ios => '15.1' }
  s.source         = { :git => '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files   = '**/*.{h,m,mm,swift}'
  s.swift_version  = '5.9'
end
