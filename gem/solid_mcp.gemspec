# frozen_string_literal: true

require_relative "lib/solid_mcp/version"

Gem::Specification.new do |spec|
  spec.name = "solid_mcp"
  spec.version = SolidMCP::VERSION
  spec.authors = [ "Abdelkader Boudih" ]
  spec.email = [ "terminale@gmail.com" ]
  spec.summary = "MCP edge server in front of Rails and ActionMCP"
  spec.description = "A Rust MCP edge (mcp-host) that speaks MCP to clients while Rails, through ActionMCP, " \
                     "decides who the caller is and runs the tools."
  spec.homepage = "https://github.com/seuros/solid_mcp"
  spec.license = "MIT"
  spec.required_ruby_version = ">= 4.0"

  spec.metadata["homepage_uri"] = spec.homepage
  spec.metadata["source_code_uri"] = spec.homepage
  spec.metadata["rubygems_mfa_required"] = "true"

  # Set by `rake native:package[<platform>]`, which stages vendor/<platform>/bin/solid_mcp.
  platform = ENV.fetch("SOLID_MCP_PLATFORM", "")
  spec.platform = platform unless platform.empty?

  spec.files = Dir["lib/**/*.rb", "lib/**/*.ru", "exe/*", "vendor/*/bin/solid_mcp", "LICENSE.txt", "README.md"]
  spec.bindir = "exe"
  spec.executables = [ "solid_mcp" ]
  spec.require_paths = [ "lib" ]

  spec.add_dependency "actionmcp", ">= 0.300.0"
  spec.add_dependency "railties", ">= 8.1"
  spec.add_dependency "shuttlebay", ">= 0.2.1"
end
