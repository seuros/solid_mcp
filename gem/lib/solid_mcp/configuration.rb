# frozen_string_literal: true

require "base64"

module SolidMCP
  class Configuration
    OPTIONS = %i[rpc_token mount_path].freeze

    # @return [String, nil] the bearer the edge presents; defaults to SOLID_MCP_RPC_TOKEN_BASE64
    attr_writer :rpc_token
    attr_accessor :mount_path

    def initialize
      @mount_path = "/_solid_mcp/v1"
    end

    def rpc_token
      @rpc_token ||= begin
        encoded = ENV.fetch("SOLID_MCP_RPC_TOKEN_BASE64", "")
        Base64.strict_decode64(encoded) unless encoded.empty?
      end
    end

    # @param options [Hash] config.solid_mcp; unknown keys raise at boot
    def assign(options)
      options.each do |name, value|
        raise ArgumentError, "unknown solid_mcp option #{name.inspect}" unless OPTIONS.include?(name.to_sym)

        public_send(:"#{name}=", value)
      end
    end
  end
end
