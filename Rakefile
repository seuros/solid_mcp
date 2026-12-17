# frozen_string_literal: true

# Platform gems: each vendors one edge binary under vendor/<platform>/bin/solid_mcp.
# Cargo.toml is the version authority; release-please keeps the gem's version in lockstep.

require "fileutils"
require "tmpdir"

module SolidMCPRelease
  ROOT = __dir__
  GEM_DIR = File.join(ROOT, "gem")
  PKG_DIR = File.join(ROOT, "pkg")

  # GNU spelled out: RubyGems treats a bare *-linux as matching musl too.
  PLATFORM_TARGETS = {
    "arm64-darwin" => "aarch64-apple-darwin",
    "x86_64-darwin" => "x86_64-apple-darwin",
    "x86_64-linux-gnu" => "x86_64-unknown-linux-gnu",
    "aarch64-linux-gnu" => "aarch64-unknown-linux-gnu",
    "x86_64-linux-musl" => "x86_64-unknown-linux-musl"
  }.freeze

  # rama-dns binds res_nsearch, exported unprefixed from glibc 2.34.
  GLIBC_VERSION = "2.34"
  MACOS_DEPLOYMENT_TARGET = "13.0"

  module_function

  def crate_version
    File.read(File.join(ROOT, "Cargo.toml"))[/^version\s*=\s*"([^"]+)"/, 1] or abort "Cargo.toml has no version"
  end

  def gem_version
    File.read(File.join(GEM_DIR, "lib/solid_mcp/version.rb"))[/VERSION = "([^"]+)"/, 1]
  end

  def check_lockstep!
    return if crate_version == gem_version

    abort "Cargo.toml #{crate_version} and the gem's #{gem_version} differ"
  end

  def target_for(platform)
    PLATFORM_TARGETS.fetch(platform) { abort "unknown platform #{platform}: #{PLATFORM_TARGETS.keys.join(', ')}" }
  end

  def binary_for(target)
    File.join(ROOT, "target", target, "release", "solid_mcp")
  end

  # Build the gem from a copy of gem/, so vendor/ never lands in the checkout.
  def build_gem(platform: nil)
    check_lockstep!
    FileUtils.mkdir_p(PKG_DIR)
    Dir.mktmpdir("solid_mcp-gem") do |stage|
      FileUtils.cp_r(Dir[File.join(GEM_DIR, "{lib,exe,LICENSE.txt,README.md,solid_mcp.gemspec}")], stage)
      if platform
        bin = File.join(stage, "vendor", platform, "bin")
        FileUtils.mkdir_p(bin)
        FileUtils.install(binary_for(target_for(platform)), bin, mode: 0o755)
      end
      env = { "SOLID_MCP_PLATFORM" => platform.to_s }
      Dir.chdir(stage) { system(env, "gem", "build", "solid_mcp.gemspec", exception: true) }
      FileUtils.mv(Dir[File.join(stage, "*.gem")], PKG_DIR)
    end
  end
end

namespace :native do
  desc "Build the edge for a Rust target; builder is build or zigbuild (glibc floor)"
  task :build, [:target, :builder] do |_, args|
    target = args.fetch(:target)
    env = {}
    env["MACOSX_DEPLOYMENT_TARGET"] = SolidMCPRelease::MACOS_DEPLOYMENT_TARGET if target.end_with?("-apple-darwin")
    command =
      if args[:builder] == "zigbuild"
        [ "cargo", "zigbuild", "--locked", "--release", "--target", "#{target}.#{SolidMCPRelease::GLIBC_VERSION}" ]
      else
        [ "cargo", "build", "--locked", "--release", "--target", target ]
      end
    system(env, *command, exception: true)
  end

  desc "Package the platform gem around the binary native:build made"
  task :package, [:platform] do |_, args|
    SolidMCPRelease.build_gem(platform: args.fetch(:platform))
  end

  desc "The ruby-platform gem: no binary, for lockfiles that list ruby"
  task :source do
    SolidMCPRelease.build_gem
  end
end

namespace :gems do
  release_version = ->(tag) { (tag || "v#{SolidMCPRelease.crate_version}").delete_prefix("v") }

  desc "Download the gems CI attached to a GitHub release into pkg/ (default tag: v<version>)"
  task :fetch, [:tag] do |_task, args|
    version = release_version.call(args[:tag])
    sh "gh", "release", "download", "v#{version}", "--repo", "seuros/solid_mcp",
       "--pattern", "solid_mcp-#{version}*.gem", "--dir", "pkg", "--clobber"
  end

  desc "Fetch a release's gems, then push each to rubygems.org (GEM_OTP: one code for all)"
  task :push, [:tag] => :fetch do |_task, args|
    gems = Dir["pkg/solid_mcp-#{release_version.call(args[:tag])}*.gem"]
    abort "no gems in pkg/ for this release" if gems.empty?

    otp = ENV.fetch("GEM_OTP", "")
    otp = otp.empty? ? [] : [ "--otp", otp ]
    failed = gems.reject { |gem| system("gem", "push", gem, *otp) }
    abort "not pushed: #{failed.join(', ')}" if failed.any?
  end
end
