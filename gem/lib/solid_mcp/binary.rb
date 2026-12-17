# frozen_string_literal: true

module SolidMCP
  # The edge binary a platform gem vendors under vendor/<platform>/bin.
  module Binary
    GEM_ROOT = File.expand_path("../..", __dir__)

    module_function

    # @return [String, nil] SOLID_MCP_BINARY, else the vendored binary
    def path
      override = ENV.fetch("SOLID_MCP_BINARY", "")
      return override unless override.empty?

      Dir[File.join(GEM_ROOT, "vendor", "*", "bin", "solid_mcp")].first
    end

    # Exec the edge with the gem's rackup and the current directory as the app.
    def exec(argv)
      binary = path or abort <<~MESSAGE
        solid_mcp: no edge binary for #{Gem::Platform.local}. Install a platform gem, or build one and
        point SOLID_MCP_BINARY at it: cargo install --git https://github.com/seuros/solid_mcp
      MESSAGE
      ENV["SOLID_MCP_RACKUP"] ||= File.expand_path("edge.ru", __dir__)
      ENV["SOLID_MCP_APP_DIR"] ||= Dir.pwd
      Kernel.exec(binary, *argv)
    end
  end
end
