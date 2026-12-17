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

    # Visible ASCII once decoded: the edge sends it in an Authorization header
    TOKEN_FORMAT = /\A[\x21-\x7E]+\z/

    def rpc_token
      @rpc_token ||= begin
        encoded = ENV.fetch("SOLID_MCP_RPC_TOKEN_BASE64", "")
        decoded = Base64.strict_decode64(encoded) unless encoded.empty?
        if decoded && !decoded.match?(TOKEN_FORMAT)
          raise ArgumentError, "SOLID_MCP_RPC_TOKEN_BASE64 must decode to visible ASCII text"
        end

        decoded
      end
    end

    # Never decodes or validates the token: inspecting a broken configuration still works
    def inspect
      token = @rpc_token || ENV.fetch("SOLID_MCP_RPC_TOKEN_BASE64", "").presence
      "#<#{self.class.name} mount_path=#{mount_path.inspect} rpc_token=#{token ? '[FILTERED]' : 'nil'}>"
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
